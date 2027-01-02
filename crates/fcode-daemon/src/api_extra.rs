// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Swarm, model catalog, memory, and streaming API extensions.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::Json;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{delete, get, post};
use fcode_core::EngineNotification;
use fcode_mcp::ssrf::SsrfGuard;
use fcode_memory::{MemoryId, MemoryLayer};
use fcode_provider::config_store::{get_workspace_override, load_settings};
use fcode_provider::{ProviderCatalog, VULTR_BASE_URL};
use fcode_swarm::{SwarmConfig, SwarmEvent, SwarmId, SwarmRoutingPolicy, resolve_swarm_config};
use futures::stream::Stream;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::config_raw::ConfigRoots;
use crate::remote_api::AuthenticatedDevice;
use crate::schedule;
use crate::state::DaemonState;
use crate::swarm_runtime;

/// Router fragment for non-session APIs.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/models", get(models))
        .route("/api/v1/providers", get(providers))
        .route("/api/v1/system/info", get(system_info))
        .route("/api/v1/memory", get(memory_list).post(memory_put))
        .route("/api/v1/memory/search", get(memory_search))
        .route("/api/v1/memory/oplog", get(memory_oplog))
        .route("/api/v1/memory/{id}", delete(memory_delete))
        .route("/api/v1/swarms", get(swarm_list).post(swarm_start))
        .route("/api/v1/swarms/{id}", get(swarm_view))
        .route("/api/v1/swarms/{id}/events", get(swarm_events))
        .route("/api/v1/swarms/{id}/stream", get(swarm_stream))
        .route("/api/v1/sessions/{id}/stream", get(session_stream))
        .route("/api/v1/schedules", get(schedule_list).post(schedule_add))
        .route("/api/v1/schedules/{id}", delete(schedule_remove))
        .route("/api/v1/schedules/{id}/toggle", post(schedule_toggle))
        .route("/api/v1/mcp", get(mcp_list).post(mcp_add))
        .route("/api/v1/mcp/runtime", get(mcp_runtime))
        .route("/api/v1/mcp/{name}", delete(mcp_remove))
        .route("/api/v1/mcp/{name}/toggle", post(mcp_toggle))
        .route("/api/v1/mcp/{name}/tools/toggle", post(mcp_tool_toggle))
        .route("/api/v1/extensions", get(extensions_list))
        .route("/api/v1/workspaces/authorize", post(authorize_workspace))
        .route("/api/v1/files", get(workspace_files))
        .route("/api/v1/files/content", get(workspace_file_content))
        .route("/api/v1/skills", get(skills_list).post(skills_add))
        .route("/api/v1/skills/{name}/toggle", post(skills_toggle))
        .route(
            "/api/v1/sessions/{id}/instructions",
            get(session_instructions).post(set_session_instructions),
        )
        .route("/api/v1/connectors", post(connector_add))
        .merge(crate::config_raw::router())
        .merge(crate::providers_api::router())
        .merge(crate::automations_api::router())
        .merge(crate::plugins_api::router())
        .merge(crate::verticals::router())
        .merge(crate::notes_api::router())
        .merge(crate::workspace_lock::router())
        .merge(crate::worktree_api::router())
        .merge(crate::telemetry_api::router())
        .merge(crate::posthog::router())
        .merge(crate::updater::router())
        .merge(crate::environments::router())
        .merge(crate::importer::router())
}

#[derive(Debug, Deserialize)]
struct ExtensionsQuery {
    cwd: Option<String>,
    environment_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AuthorizeWorkspaceBody {
    cwd: String,
    #[serde(default)]
    environment_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WorkspaceFilesQuery {
    cwd: Option<String>,
    environment_id: Option<String>,
    q: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct WorkspaceFileContentQuery {
    cwd: String,
    environment_id: Option<String>,
    path: String,
}

fn resolved_environment_id(state: &DaemonState, requested: Option<String>) -> String {
    requested
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| state.environments.active())
}

fn authorized_workspace_scope(
    state: &DaemonState,
    env_id: &str,
    cwd: &str,
) -> Result<String, (StatusCode, Json<Value>)> {
    let scope = crate::dispatcher::workspace_scope(env_id, cwd)
        .map_err(|error| api_error(StatusCode::BAD_REQUEST, "cwd", error))?;
    if !state.workspace_authorized(env_id, &scope) {
        return Err(api_error(
            StatusCode::FORBIDDEN,
            "workspace_not_authorized",
            "workspace must be authorized before listing or reading files",
        ));
    }
    Ok(scope)
}

async fn authorize_workspace(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<AuthorizeWorkspaceBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let env_id = resolved_environment_id(&state, body.environment_id);
    if body.cwd.trim().is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "cwd",
            "cwd must not be empty",
        ));
    }
    let scope = crate::dispatcher::workspace_scope(&env_id, &body.cwd)
        .map_err(|error| api_error(StatusCode::BAD_REQUEST, "cwd", error))?;
    state.authorize_workspace(&env_id, &scope);
    Ok(Json(json!({
        "ok": true,
        "cwd": scope,
        "environment_id": env_id,
    })))
}

async fn workspace_files(
    State(state): State<Arc<DaemonState>>,
    Query(query): Query<WorkspaceFilesQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let env_id = resolved_environment_id(&state, query.environment_id);
    let cwd = query
        .cwd
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| api_error(StatusCode::BAD_REQUEST, "cwd", "cwd is required"))?;
    let scope = authorized_workspace_scope(&state, &env_id, &cwd)?;
    let list_limit = query.limit.unwrap_or(5000).clamp(1, 20_000);
    let all = crate::dispatcher::list_workspace_files(&env_id, &scope, 20_000)
        .await
        .map_err(|error| api_error(StatusCode::BAD_REQUEST, "files", error))?;
    let total = all.len();
    let needle = query.q.unwrap_or_default().trim().to_ascii_lowercase();
    let filtered = if needle.is_empty() {
        all
    } else {
        all.into_iter()
            .filter(|file| file.to_ascii_lowercase().contains(&needle))
            .collect()
    };
    let truncated = filtered.len() > list_limit;
    let files = filtered.into_iter().take(list_limit).collect::<Vec<_>>();
    Ok(Json(json!({
        "files": files,
        "total": total,
        "truncated": truncated,
        "environment_id": env_id,
    })))
}

async fn workspace_file_content(
    State(state): State<Arc<DaemonState>>,
    Query(query): Query<WorkspaceFileContentQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let env_id = resolved_environment_id(&state, query.environment_id);
    let scope = authorized_workspace_scope(&state, &env_id, &query.cwd)?;
    let (content, truncated) =
        crate::dispatcher::read_workspace_file(&env_id, &scope, &query.path, 64 * 1024)
            .await
            .map_err(|error| api_error(StatusCode::BAD_REQUEST, "file_content", error))?;
    Ok(Json(json!({
        "path": query.path,
        "content": content,
        "truncated": truncated,
    })))
}

async fn extensions_list(
    State(state): State<Arc<DaemonState>>,
    roots: Option<Extension<ConfigRoots>>,
    Query(query): Query<ExtensionsQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let roots = ConfigRoots::resolve(roots);
    let env_id = resolved_environment_id(&state, query.environment_id);
    let raw_cwd = query.cwd.unwrap_or_else(|| {
        std::env::current_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from("."))
            .to_string_lossy()
            .to_string()
    });
    let roots_for_paths = roots.clone();
    let env_id_for_scope = env_id.clone();
    let (skills, plugin_scan, workspaces, skill_roots, cwd_text) =
        tokio::task::spawn_blocking(move || {
            let cwd_text = crate::dispatcher::workspace_scope(&env_id_for_scope, &raw_cwd)
                .map_err(|error| api_error(StatusCode::BAD_REQUEST, "cwd", error))?;
            let cwd = std::path::PathBuf::from(&cwd_text);
            Ok::<_, (StatusCode, Json<Value>)>((
                crate::extensions::discover_skills_from(&cwd, &roots.plugins_file),
                crate::extensions::discover_plugins_detailed(&cwd),
                crate::extensions::load_workspaces(),
                crate::extensions::skill_roots_display(&cwd),
                cwd_text,
            ))
        })
        .await
        .map_err(|error| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "extensions",
                error.to_string(),
            )
        })??;
    let files = match crate::dispatcher::workspace_scope(&env_id, &cwd_text) {
        Ok(scope) if state.workspace_authorized(&env_id, &scope) => {
            crate::dispatcher::list_workspace_files(&env_id, &scope, 5000)
                .await
                .unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let workspace_instructions_enabled =
        crate::extensions::workspace_instructions_enabled(&roots_for_paths.plugins_file);
    let remote = env_id != crate::environments::DEFAULT_ENVIRONMENT_ID;
    let instructions =
        instructions_payload(&cwd_text, None, workspace_instructions_enabled, remote);
    let connectors = crate::extensions::CONNECTORS
        .iter()
        .map(|connector| {
            json!({
                "name": connector.name,
                "description": connector.description,
                "command": connector.command,
                "credential_env": connector.env,
            })
        })
        .collect::<Vec<_>>();
    let global = crate::extensions::config_dir();
    Ok(Json(json!({
        "skills": skills,
        "skill_roots": skill_roots,
        "paths": {
            "skills_global": crate::extensions::display_path(&global.join("skills")),
            "plugins_global": crate::extensions::display_path(&global.join("plugins")),
            "mcp": crate::extensions::display_path(&roots_for_paths.mcp_file),
        },
        "plugins": plugin_scan.plugins,
        "broken_plugins": plugin_scan.broken,
        "connectors": connectors,
        "workspaces": workspaces,
        "files": files,
        "workspace_instructions": instructions,
    })))
}

/// Serialize the repository instruction files in use for one workspace.
///
/// Remote sessions and non-local environments never read daemon-host
/// instruction files, so their payload is empty even if the same absolute
/// path exists on the host. `working_dir` is the selected child repository for
/// local multi-repo sessions; discovery then walks from `cwd` (the session
/// workspace root) down to that directory.
pub(crate) fn instructions_payload(
    cwd: &str,
    working_dir: Option<&str>,
    enabled: bool,
    remote: bool,
) -> Value {
    let limits = json!({
        "per_file_bytes": fcode_core::MAX_INSTRUCTION_FILE_BYTES,
        "total_bytes": fcode_core::MAX_INSTRUCTION_TOTAL_BYTES,
    });
    if remote {
        return json!({
            "enabled": enabled,
            "root": "",
            "files": [],
            "in_use": false,
            "warnings": [],
            "notices": [],
            "truncated": false,
            "skipped": false,
            "total_bytes": 0,
            "limits": limits,
        });
    }
    let root = std::path::Path::new(cwd);
    let discovered = match working_dir {
        Some(selected) if std::path::Path::new(selected) != root => {
            fcode_core::discover_workspace_instructions_from_root(
                root,
                std::path::Path::new(selected),
            )
        }
        _ => fcode_core::discover_workspace_instructions(root),
    };
    let in_use = enabled && discovered.files.iter().any(|file| !file.skipped);
    let files = discovered
        .files
        .iter()
        .map(|file| {
            json!({
                "path": file.path,
                "in_use": enabled && !file.skipped,
                "original_bytes": file.original_bytes,
                "included_bytes": file.included_bytes,
                "truncated": file.truncated,
                "skipped": file.skipped,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "enabled": enabled,
        "root": discovered.root,
        "files": files,
        "in_use": in_use,
        "warnings": discovered.warnings,
        "notices": discovered.user_notices(),
        "truncated": discovered.truncated,
        "skipped": discovered.skipped,
        "total_bytes": discovered.total_bytes,
        "limits": limits,
    })
}

fn parse_session_id_for_instructions(
    id: &str,
) -> Result<fcode_protocol::SessionId, (StatusCode, Json<Value>)> {
    fcode_protocol::SessionId::from_str(id).map_err(|error| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_session_id",
            error.to_string(),
        )
    })
}

async fn session_instructions(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let session_id = parse_session_id_for_instructions(&id)?;
    let snapshot = state.engine.snapshot(session_id).map_err(|error| {
        api_error(
            StatusCode::NOT_FOUND,
            "session_not_found",
            error.to_string(),
        )
    })?;
    let enabled = state
        .engine
        .session_options(session_id)
        .workspace_instructions
        != Some(false);
    let remote = state.session_uses_remote_workspace(session_id);
    let working_dir = state.session_instruction_working_dir(session_id);
    Ok(Json(json!({
        "session_id": session_id.to_string(),
        "workspace_instructions": instructions_payload(
            &snapshot.summary.cwd,
            working_dir.as_deref(),
            enabled,
            remote,
        ),
    })))
}

#[derive(Debug, Deserialize)]
struct SessionInstructionsBody {
    #[serde(alias = "workspace_instructions")]
    enabled: bool,
}

async fn set_session_instructions(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<SessionInstructionsBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let session_id = parse_session_id_for_instructions(&id)?;
    let snapshot = state.engine.snapshot(session_id).map_err(|error| {
        api_error(
            StatusCode::NOT_FOUND,
            "session_not_found",
            error.to_string(),
        )
    })?;
    state
        .engine
        .update_session_options(session_id, |options| {
            options.workspace_instructions = Some(body.enabled);
        })
        .map_err(|error| api_error(StatusCode::BAD_REQUEST, "session", error.to_string()))?;
    let remote = state.session_uses_remote_workspace(session_id);
    let working_dir = state.session_instruction_working_dir(session_id);
    Ok(Json(json!({
        "ok": true,
        "session_id": session_id.to_string(),
        "workspace_instructions": instructions_payload(
            &snapshot.summary.cwd,
            working_dir.as_deref(),
            body.enabled,
            remote,
        ),
    })))
}

fn skills_paths(cwd: &std::path::Path, roots: &ConfigRoots) -> Value {
    let global = crate::extensions::config_dir();
    json!({
        "skills_global": crate::extensions::display_path(&global.join("skills")),
        "skills_workspace": crate::extensions::display_path(&cwd.join(".fcode").join("skills")),
        "plugins_global": crate::extensions::display_path(&global.join("plugins")),
        "plugins_workspace": crate::extensions::display_path(&cwd.join(".fcode").join("plugins")),
        "mcp": crate::extensions::display_path(&roots.mcp_file),
    })
}

fn resolve_skill_cwd(raw: Option<String>) -> Result<std::path::PathBuf, (StatusCode, Json<Value>)> {
    let candidate = raw.map_or_else(
        || std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
        std::path::PathBuf::from,
    );
    dunce::canonicalize(&candidate)
        .map_err(|error| api_error(StatusCode::BAD_REQUEST, "cwd", error.to_string()))
}

async fn skills_list(
    roots: Option<Extension<ConfigRoots>>,
    Query(query): Query<ExtensionsQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let roots = ConfigRoots::resolve(roots);
    let raw_cwd = query.cwd;
    let value = tokio::task::spawn_blocking(move || -> Result<Value, (StatusCode, Json<Value>)> {
        let cwd = resolve_skill_cwd(raw_cwd)?;
        let skills = crate::extensions::discover_skills_from(&cwd, &roots.plugins_file);
        let skill_roots = crate::extensions::skill_roots_display(&cwd);
        Ok(json!({
            "skills": skills,
            "roots": skill_roots,
            "paths": skills_paths(&cwd, &roots),
        }))
    })
    .await
    .map_err(|error| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "skills",
            error.to_string(),
        )
    })??;
    Ok(Json(value))
}

#[derive(Debug, Deserialize)]
struct SkillCreateBody {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default = "workspace_scope")]
    scope: String,
    #[serde(default)]
    cwd: Option<String>,
}

fn workspace_scope() -> String {
    "workspace".to_string()
}

async fn skills_add(
    roots: Option<Extension<ConfigRoots>>,
    Json(body): Json<SkillCreateBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let roots = ConfigRoots::resolve(roots);
    let value = tokio::task::spawn_blocking(move || -> Result<Value, (StatusCode, Json<Value>)> {
        let cwd = resolve_skill_cwd(body.cwd)?;
        let workspace = match body.scope.as_str() {
            "workspace" => Some(cwd.as_path()),
            "global" => None,
            other => {
                return Err(api_error(
                    StatusCode::BAD_REQUEST,
                    "skill_scope",
                    format!("scope must be workspace or global (got `{other}`)"),
                ));
            }
        };
        let path =
            crate::extensions::scaffold_skill(workspace, body.name.trim(), &body.description)
                .map_err(|error| api_error(StatusCode::BAD_REQUEST, "skill", error))?;
        let skills = crate::extensions::discover_skills_from(&cwd, &roots.plugins_file);
        Ok(json!({
            "ok": true,
            "path": crate::extensions::display_path(&path),
            "skills": skills,
            "roots": crate::extensions::skill_roots_display(&cwd),
            "paths": skills_paths(&cwd, &roots),
        }))
    })
    .await
    .map_err(|error| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "skills",
            error.to_string(),
        )
    })??;
    Ok(Json(value))
}

#[derive(Debug, Deserialize)]
struct SkillToggleBody {
    enabled: bool,
    #[serde(default)]
    cwd: Option<String>,
}

async fn skills_toggle(
    State(_state): State<Arc<DaemonState>>,
    roots: Option<Extension<ConfigRoots>>,
    Path(name): Path<String>,
    Json(body): Json<SkillToggleBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let roots = ConfigRoots::resolve(roots);
    let value = tokio::task::spawn_blocking(move || -> Result<Value, (StatusCode, Json<Value>)> {
        let cwd = resolve_skill_cwd(body.cwd)?;
        crate::extensions::set_skill_enabled(&cwd, &roots.plugins_file, &name, body.enabled)
            .map_err(|error| api_error(StatusCode::BAD_REQUEST, "skill", error))?;
        let skills = crate::extensions::discover_skills_from(&cwd, &roots.plugins_file);
        Ok(json!({
            "ok": true,
            "name": name,
            "enabled": body.enabled,
            "skills": skills,
            "roots": crate::extensions::skill_roots_display(&cwd),
            "paths": skills_paths(&cwd, &roots),
        }))
    })
    .await
    .map_err(|error| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "skills",
            error.to_string(),
        )
    })??;
    Ok(Json(value))
}

#[derive(Debug, Deserialize)]
struct ConnectorBody {
    name: String,
    #[serde(default = "global_scope")]
    scope: String,
    #[serde(default)]
    project: Option<String>,
}

async fn connector_add(
    Json(body): Json<ConnectorBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let entry = crate::extensions::add_connector(
        &body.name,
        &body.scope,
        body.project.as_deref().map(std::path::Path::new),
    )
    .map_err(|error| api_error(StatusCode::BAD_REQUEST, "connector", error))?;
    Ok(Json(json!({"connector": entry})))
}

async fn schedule_list() -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let path = schedule::default_schedules_path();
    let file = schedule::load(&path).map_err(|error| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "schedule",
            error.to_string(),
        )
    })?;
    Ok(Json(json!({"jobs": file.jobs})))
}

#[derive(Debug, Deserialize)]
struct ScheduleBody {
    cron: String,
    prompt: String,
    cwd: String,
    model: String,
}

async fn schedule_add(
    Json(body): Json<ScheduleBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let cwd = dunce::canonicalize(&body.cwd)
        .map_err(|error| api_error(StatusCode::BAD_REQUEST, "invalid_cwd", error.to_string()))?;
    let path = schedule::default_schedules_path();
    let job = schedule::add(
        &path,
        &body.cron,
        &body.prompt,
        &cwd.display().to_string(),
        &body.model,
    )
    .map_err(|error| api_error(StatusCode::BAD_REQUEST, "schedule", error.to_string()))?;
    Ok(Json(json!({"job": job})))
}

async fn schedule_remove(Path(id): Path<String>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let path = schedule::default_schedules_path();
    schedule::remove(&path, &id)
        .map_err(|error| api_error(StatusCode::NOT_FOUND, "schedule", error.to_string()))?;
    Ok(Json(json!({"deleted": true})))
}

#[derive(Debug, Deserialize, Default)]
struct ToggleBody {
    #[serde(default)]
    enabled: Option<bool>,
}

async fn schedule_toggle(
    Path(id): Path<String>,
    body: Option<Json<ToggleBody>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let path = schedule::default_schedules_path();
    let enabled = schedule::toggle(&path, &id, body.and_then(|body| body.enabled))
        .map_err(|error| api_error(StatusCode::NOT_FOUND, "schedule", error.to_string()))?;
    Ok(Json(json!({"id": id, "enabled": enabled})))
}

/// Mask replacing every secret value in MCP API responses. Raw credentials
/// live only in the on-disk registry, which is backed up by the loopback-only
/// raw config editor.
const SECRET_MASK: &str = "********";

/// Transport names accepted at registration time.
const MCP_TRANSPORTS: &[&str] = &["stdio", "streamable_http", "sse"];

/// Auth-mode names accepted at registration time.
const MCP_AUTH_MODES: &[&str] = &["none", "bearer", "headers", "oauth"];

/// Header names whose values never leave the daemon in cleartext.
fn is_sensitive_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "authorization"
        || lower == "proxy-authorization"
        || lower == "cookie"
        || lower == "auth"
        || lower.contains("auth")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("key")
        || lower.contains("password")
}

/// Environment variable names whose values are masked in API responses.
fn is_sensitive_env(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "auth"
        || lower.contains("auth")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("key")
        || lower.contains("password")
        || lower.contains("credential")
}

fn masked_map(
    server: &Value,
    field: &str,
    is_sensitive: fn(&str) -> bool,
) -> serde_json::Map<String, Value> {
    server
        .get(field)
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        if is_sensitive(key) {
                            json!(SECRET_MASK)
                        } else {
                            value.clone()
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Response shape for one MCP server: transport, url, auth mode, status and
/// `has_auth` are always exposed; raw bearer tokens are stripped entirely and
/// sensitive header/env values are masked.
fn scrub_mcp_server(server: &Value) -> Value {
    let enabled = server["enabled"].as_bool().unwrap_or(true);
    let transport = match server["transport"].as_str() {
        Some("streamable_http") => "streamable_http",
        Some("sse") => "sse",
        _ => "stdio",
    };
    let auth_mode = match server["auth_mode"].as_str() {
        Some("bearer") => "bearer",
        Some("headers") => "headers",
        Some("oauth") => "oauth",
        _ => "none",
    };
    let bearer_present = server["bearer_token"]
        .as_str()
        .is_some_and(|token| !token.is_empty());
    let headers = masked_map(server, "headers", is_sensitive_header);
    let env = masked_map(server, "env", is_sensitive_env);
    let has_auth = auth_mode != "none" || bearer_present || !headers.is_empty();
    json!({
        "name": server["name"],
        "transport": transport,
        "command": server.get("command").cloned().unwrap_or_else(|| json!("")),
        "args": server.get("args").cloned().unwrap_or_else(|| json!([])),
        "url": server.get("url").cloned().unwrap_or(Value::Null),
        "env": env,
        "auth_mode": auth_mode,
        "has_auth": has_auth,
        "headers": headers,
        "oauth_client_id": server.get("oauth_client_id").cloned().unwrap_or(Value::Null),
        "scope": server.get("scope").cloned().unwrap_or_else(|| json!("global")),
        "project": server.get("project").cloned().unwrap_or(Value::Null),
        "enabled": enabled,
        "builtin": server.get("builtin").cloned().unwrap_or(json!(false)),
        "description": server.get("description").cloned().unwrap_or(Value::Null),
        "credential_env": server.get("credential_env").cloned().unwrap_or(Value::Null),
        "status": if enabled { "ready" } else { "disabled" },
    })
}

fn default_internal_mcp_servers() -> Vec<Value> {
    fcode_mcp::Preset::all()
        .into_iter()
        .map(|preset| {
            json!({
                "name": preset.as_str(),
                "transport": "stdio",
                "command": format!("fcode-mcp --preset {}", preset.as_str()),
                "scope": "builtin",
                "project": null,
                "enabled": true,
                "builtin": true,
                "auth_mode": "none",
                "url": null,
                "description": preset.description(),
                "credential_env": null,
            })
        })
        .collect()
}

fn load_mcp_servers_raw(roots: &ConfigRoots) -> Result<Vec<Value>, String> {
    let path = &roots.mcp_file;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    Ok(value["servers"].as_array().cloned().unwrap_or_default())
}

fn load_mcp_servers(roots: &ConfigRoots) -> Result<Vec<Value>, String> {
    let stored = load_mcp_servers_raw(roots)?;
    let mut merged = default_internal_mcp_servers();
    for entry in stored {
        let Some(name) = entry["name"].as_str() else {
            continue;
        };
        if let Some(existing) = merged
            .iter_mut()
            .find(|item| item["name"].as_str() == Some(name))
        {
            if let Some(enabled) = entry["enabled"].as_bool() {
                existing["enabled"] = json!(enabled);
            }
            if let Some(cmd) = entry["command"].as_str()
                && !cmd.trim().is_empty()
            {
                existing["command"] = json!(cmd);
            }
        } else {
            merged.push(entry);
        }
    }
    Ok(merged)
}

fn public_mcp_servers(roots: &ConfigRoots) -> Result<Vec<Value>, (StatusCode, Json<Value>)> {
    let merged = load_mcp_servers(roots)
        .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, "mcp", error))?;
    Ok(merged.iter().map(scrub_mcp_server).collect())
}

fn save_mcp_servers(roots: &ConfigRoots, servers: &[Value]) -> Result<(), String> {
    let path = &roots.mcp_file;
    let text = serde_json::to_string_pretty(&json!({"servers": servers}))
        .map_err(|error| error.to_string())?;
    crate::config_raw::atomic_write(path, &text)
}

async fn mcp_list(
    roots: Option<Extension<ConfigRoots>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let roots = ConfigRoots::resolve(roots);
    Ok(Json(json!({"servers": public_mcp_servers(&roots)?})))
}

async fn mcp_runtime(State(state): State<Arc<DaemonState>>) -> Json<Value> {
    Json(state.mcp.overview())
}

#[derive(Debug, Deserialize)]
struct McpBody {
    name: String,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    args: Option<Vec<String>>,
    #[serde(default)]
    env: Option<BTreeMap<String, String>>,
    #[serde(default)]
    transport: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    auth_mode: Option<String>,
    #[serde(default)]
    bearer_token: Option<String>,
    #[serde(default)]
    headers: Option<BTreeMap<String, String>>,
    #[serde(default)]
    oauth_client_id: Option<String>,
    #[serde(default = "global_scope")]
    scope: String,
    #[serde(default)]
    project: Option<String>,
    #[serde(default = "yes")]
    enabled: bool,
}

fn global_scope() -> String {
    "global".to_string()
}

fn yes() -> bool {
    true
}

async fn mcp_add(
    roots: Option<Extension<ConfigRoots>>,
    Json(body): Json<McpBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let roots = ConfigRoots::resolve(roots);
    if body.name.trim().is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "mcp_name",
            "server name must not be empty",
        ));
    }
    if body.scope != "global" && body.scope != "project" {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "mcp_scope",
            "scope must be global or project",
        ));
    }
    if body.scope == "project" && body.project.is_none() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "mcp_scope",
            "project scope requires a project path",
        ));
    }
    let transport = body.transport.as_deref().unwrap_or("stdio");
    if !MCP_TRANSPORTS.contains(&transport) {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "mcp_transport",
            "transport must be stdio, streamable_http or sse",
        ));
    }
    let auth_mode = body.auth_mode.as_deref().unwrap_or("none");
    if !MCP_AUTH_MODES.contains(&auth_mode) {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "mcp_auth_mode",
            "auth_mode must be none, bearer, headers or oauth",
        ));
    }
    let command = body.command.filter(|command| !command.trim().is_empty());
    let url = body.url.filter(|url| !url.trim().is_empty());
    let bearer = body.bearer_token.filter(|token| !token.trim().is_empty());
    let headers = body.headers.filter(|headers| !headers.is_empty());
    let mut entry = json!({
        "name": body.name,
        "transport": transport,
        "scope": body.scope,
        "project": body.project,
        "enabled": body.enabled,
        "auth_mode": auth_mode,
    });
    match transport {
        "streamable_http" | "sse" => {
            let Some(raw_url) = url else {
                return Err(api_error(
                    StatusCode::BAD_REQUEST,
                    "mcp_url",
                    format!("{transport} transport requires a url"),
                ));
            };
            if command.is_some() {
                return Err(api_error(
                    StatusCode::BAD_REQUEST,
                    "mcp_command",
                    "command is only valid for the stdio transport",
                ));
            }
            let parsed = Url::parse(&raw_url).map_err(|error| {
                api_error(
                    StatusCode::BAD_REQUEST,
                    "mcp_url",
                    format!("invalid url: {error}"),
                )
            })?;
            // Every remote endpoint passes the same guard as OAuth metadata:
            // https-only, no embedded credentials, no metadata hosts, and no
            // private/loopback/link-local literal addresses. Never weakened.
            if let Err(error) = SsrfGuard::new(&parsed) {
                return Err(api_error(
                    StatusCode::BAD_REQUEST,
                    "mcp_ssrf",
                    format!("remote MCP url rejected: {error}"),
                ));
            }
            entry["url"] = json!(parsed.as_str());
        }
        _ => {
            let Some(command) = command else {
                return Err(api_error(
                    StatusCode::BAD_REQUEST,
                    "mcp_command",
                    "stdio transport requires a non-empty command",
                ));
            };
            if url.is_some() {
                return Err(api_error(
                    StatusCode::BAD_REQUEST,
                    "mcp_url",
                    "url is only valid for streamable_http and sse transports",
                ));
            }
            entry["command"] = json!(command);
            if let Some(args) = body.args.filter(|args| !args.is_empty()) {
                entry["args"] = json!(args);
            }
            if let Some(env) = body.env.filter(|env| !env.is_empty()) {
                entry["env"] = json!(env);
            }
        }
    }
    if auth_mode != "none" {
        if let Some(values) = headers.as_ref() {
            entry["headers"] = json!(values);
        }
        match auth_mode {
            "bearer" => {
                let Some(token) = bearer else {
                    return Err(api_error(
                        StatusCode::BAD_REQUEST,
                        "mcp_auth",
                        "auth_mode `bearer` requires a bearer_token",
                    ));
                };
                entry["bearer_token"] = json!(token);
            }
            "headers" => {
                if headers.is_none() {
                    return Err(api_error(
                        StatusCode::BAD_REQUEST,
                        "mcp_auth",
                        "auth_mode `headers` requires a non-empty headers map",
                    ));
                }
            }
            "oauth" => {
                if let Some(client_id) = body
                    .oauth_client_id
                    .filter(|client_id| !client_id.trim().is_empty())
                {
                    entry["oauth_client_id"] = json!(client_id);
                }
            }
            _ => {}
        }
    }
    let mut stored = load_mcp_servers_raw(&roots)
        .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, "mcp", error))?;
    stored.retain(|server| server["name"].as_str() != Some(body.name.as_str()));
    stored.push(entry);
    save_mcp_servers(&roots, &stored)
        .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, "mcp", error))?;
    Ok(Json(json!({"servers": public_mcp_servers(&roots)?})))
}

async fn mcp_remove(
    roots: Option<Extension<ConfigRoots>>,
    Path(name): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let roots = ConfigRoots::resolve(roots);
    let mut stored = load_mcp_servers_raw(&roots)
        .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, "mcp", error))?;
    let before = stored.len();
    stored.retain(|server| server["name"].as_str() != Some(name.as_str()));
    if stored.len() == before {
        return Err(api_error(StatusCode::NOT_FOUND, "mcp", "unknown server"));
    }
    save_mcp_servers(&roots, &stored)
        .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, "mcp", error))?;
    Ok(Json(json!({"deleted": true})))
}

async fn mcp_toggle(
    roots: Option<Extension<ConfigRoots>>,
    Path(name): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let roots = ConfigRoots::resolve(roots);
    let mut stored = load_mcp_servers_raw(&roots)
        .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, "mcp", error))?;
    if let Some(target) = stored
        .iter_mut()
        .find(|server| server["name"].as_str() == Some(name.as_str()))
    {
        let next_enabled = !target["enabled"].as_bool().unwrap_or(true);
        target["enabled"] = json!(next_enabled);
        save_mcp_servers(&roots, &stored)
            .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, "mcp", error))?;
        return Ok(Json(
            json!({"id": name, "enabled": next_enabled, "servers": public_mcp_servers(&roots)?}),
        ));
    }
    if default_internal_mcp_servers()
        .iter()
        .any(|server| server["name"].as_str() == Some(name.as_str()))
    {
        stored.push(json!({"name": name, "enabled": false}));
        save_mcp_servers(&roots, &stored)
            .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, "mcp", error))?;
        return Ok(Json(
            json!({"id": name, "enabled": false, "servers": public_mcp_servers(&roots)?}),
        ));
    }
    Err(api_error(StatusCode::NOT_FOUND, "mcp", "unknown server"))
}

#[derive(Debug, Deserialize)]
struct McpToolToggleBody {
    tool: String,
    enabled: bool,
}

async fn mcp_tool_toggle(
    roots: Option<Extension<ConfigRoots>>,
    Path(name): Path<String>,
    Json(body): Json<McpToolToggleBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let tool = body.tool.trim();
    if tool.is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "mcp",
            "tool name must not be empty",
        ));
    }
    let roots = ConfigRoots::resolve(roots);
    let mut stored = load_mcp_servers_raw(&roots)
        .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, "mcp", error))?;
    let Some(target) = stored
        .iter_mut()
        .find(|server| server["name"].as_str() == Some(name.as_str()))
    else {
        return Err(api_error(StatusCode::NOT_FOUND, "mcp", "unknown server"));
    };
    let mut disabled: Vec<String> = target
        .get("disabled_tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(ToString::to_string)
        .collect();
    if body.enabled {
        disabled.retain(|entry| entry != tool);
    } else if !disabled.iter().any(|entry| entry == tool) {
        disabled.push(tool.to_string());
    }
    target["disabled_tools"] = json!(disabled);
    save_mcp_servers(&roots, &stored)
        .map_err(|error| api_error(StatusCode::INTERNAL_SERVER_ERROR, "mcp", error))?;
    Ok(Json(json!({
        "server": name,
        "tool": tool,
        "enabled": body.enabled,
        "disabled_tools": disabled,
        "servers": public_mcp_servers(&roots)?,
    })))
}

fn api_error(
    status: StatusCode,
    code: &str,
    message: impl Into<String>,
) -> (StatusCode, Json<Value>) {
    (
        status,
        Json(json!({"code": code, "message": message.into()})),
    )
}

fn build_target_triple() -> &'static str {
    #[cfg(all(target_arch = "x86_64", target_os = "windows"))]
    {
        "x86_64-pc-windows-msvc"
    }
    #[cfg(all(target_arch = "aarch64", target_os = "windows"))]
    {
        "aarch64-pc-windows-msvc"
    }
    #[cfg(all(target_arch = "x86_64", target_os = "macos"))]
    {
        "x86_64-apple-darwin"
    }
    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    {
        "aarch64-apple-darwin"
    }
    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(all(target_arch = "aarch64", target_os = "linux"))]
    {
        "aarch64-unknown-linux-gnu"
    }
    #[cfg(not(any(
        all(target_arch = "x86_64", target_os = "windows"),
        all(target_arch = "aarch64", target_os = "windows"),
        all(target_arch = "x86_64", target_os = "macos"),
        all(target_arch = "aarch64", target_os = "macos"),
        all(target_arch = "x86_64", target_os = "linux"),
        all(target_arch = "aarch64", target_os = "linux")
    )))]
    {
        "unknown-target"
    }
}

async fn system_info() -> Json<Value> {
    Json(json!({
        "version": fcode_protocol::PROTOCOL_VERSION,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "target": build_target_triple(),
        "commit": fcode_protocol::BUILD_COMMIT,
        "runtime": format!(
            "Rust ({})",
            if cfg!(debug_assertions) { "debug" } else { "release" }
        ),
        "daemon": "fcode-daemon",
    }))
}

async fn models(State(state): State<Arc<DaemonState>>) -> Json<Value> {
    let catalog = ProviderCatalog::builtin().ok();
    let ready = state
        .provider
        .as_ref()
        .map(|provider| provider.ready_providers())
        .unwrap_or_default();
    let mut entries = Vec::new();
    if let Some(catalog) = catalog {
        for entry in catalog.entries() {
            for model in &entry.models {
                let capability = match model.capability {
                    fcode_provider::ModelCapability::Chat => "chat",
                    fcode_provider::ModelCapability::Image => "image",
                };
                entries.push(json!({
                    "provider": entry.provider.as_str(),
                    "model": model.model,
                    "route": format!("{}/{}", entry.provider.as_str(), model.model),
                    "capability": capability,
                    "allowlisted": true,
                    "ready": ready.iter().any(|id| id == entry.provider.as_str()),
                }));
            }
        }
    }
    if let Some(provider) = &state.provider {
        for route in provider.custom_routes() {
            let provider_name = route.split_once('/').map_or("custom", |(name, _)| name);
            entries.push(json!({
                "provider": provider_name,
                "model": route.split_once('/').map_or(route.as_str(), |(_, model)| model),
                "route": route,
                "capability": "chat",
                "allowlisted": true,
                "ready": ready.iter().any(|id| id == provider_name),
                "custom": true,
            }));
        }
    }
    Json(json!({
        "allowlist_revision": fcode_provider::ALLOWLIST_REVISION,
        "ready_providers": ready,
        "models": entries,
    }))
}

async fn providers(State(state): State<Arc<DaemonState>>) -> Json<Value> {
    let ready = state
        .provider
        .as_ref()
        .map(|provider| provider.ready_providers())
        .unwrap_or_default();
    let builtins = [("vultr", VULTR_BASE_URL)]
        .into_iter()
        .map(|(id, base_url)| {
            json!({
                "id": id,
                "base_url": base_url,
                "builtin": true,
                "ready": ready.iter().any(|name| name == id),
            })
        })
        .collect::<Vec<_>>();
    let custom = state
        .provider
        .as_ref()
        .map(|provider| {
            provider
                .custom_details()
                .into_iter()
                .map(|(name, base_url, wire, local)| {
                    json!({
                        "id": name,
                        "base_url": base_url,
                        "wire": wire.as_str(),
                        "local": local,
                        "builtin": false,
                        "ready": ready.iter().any(|ready_name| ready_name == &name),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let presets = fcode_provider::PRESETS
        .iter()
        .map(|preset| {
            json!({
                "id": preset.id,
                "name": preset.name,
                "description": preset.description,
                "base_url": preset.base_url,
                "api_key_env": preset.api_key_env,
                "wire": preset.wire.as_str(),
                "local": preset.local,
                "models": preset.models,
            })
        })
        .collect::<Vec<_>>();
    Json(json!({"builtin": builtins, "custom": custom, "presets": presets}))
}

#[derive(Debug, Deserialize)]
struct MemoryQuery {
    #[serde(default)]
    layer: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

async fn memory_list(
    State(state): State<Arc<DaemonState>>,
    Query(query): Query<MemoryQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let layer = query.layer.unwrap_or_else(|| "semantic".to_string());
    let layer = MemoryLayer::from_str(&layer)
        .map_err(|error| api_error(StatusCode::BAD_REQUEST, "invalid_layer", error.to_string()))?;
    let items = state
        .engine
        .memories(layer, query.limit.unwrap_or(50).min(500))
        .map_err(|error| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "memory",
                error.to_string(),
            )
        })?;
    Ok(Json(json!({"layer": layer.as_str(), "items": items})))
}

#[derive(Debug, Deserialize)]
struct MemoryPutBody {
    #[serde(default = "default_layer")]
    layer: String,
    content: String,
}

fn default_layer() -> String {
    "semantic".to_string()
}

async fn memory_put(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<MemoryPutBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if body.content.trim().is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "empty_memory",
            "memory content must not be empty",
        ));
    }
    let layer = MemoryLayer::from_str(&body.layer)
        .map_err(|error| api_error(StatusCode::BAD_REQUEST, "invalid_layer", error.to_string()))?;
    let item = state
        .engine
        .remember(layer, body.content)
        .map_err(|error| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "memory",
                error.to_string(),
            )
        })?;
    Ok(Json(json!({"item": item})))
}

#[derive(Debug, Deserialize)]
struct SearchQuery {
    q: String,
    #[serde(default)]
    limit: Option<u32>,
    /// `exact` (default) or `hybrid`. Hybrid uses deterministic local reranking
    /// over FTS5 candidates and makes no remote network calls.
    #[serde(default)]
    mode: Option<String>,
    /// Optional source: `journal` (default) or `memory`.
    #[serde(default)]
    source: Option<String>,
}

fn parse_search_mode(
    value: Option<&str>,
) -> Result<fcode_memory::SearchMode, (StatusCode, Json<Value>)> {
    match value
        .unwrap_or("exact")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "" | "exact" => Ok(fcode_memory::SearchMode::Exact),
        "hybrid" | "local" => Ok(fcode_memory::SearchMode::Hybrid),
        other => Err(api_error(
            StatusCode::BAD_REQUEST,
            "invalid_search_mode",
            format!("unknown search mode `{other}` (expected exact or hybrid)"),
        )),
    }
}

async fn memory_search(
    State(state): State<Arc<DaemonState>>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mode = parse_search_mode(query.mode.as_deref())?;
    let limit = query.limit.unwrap_or(50).min(200);
    let source = query
        .source
        .as_deref()
        .unwrap_or("journal")
        .trim()
        .to_ascii_lowercase();
    match source.as_str() {
        "" | "journal" | "journals" => {
            let hits = state
                .engine
                .search_journal_with_mode(&query.q, limit, mode)
                .map_err(|error| {
                    api_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "search",
                        error.to_string(),
                    )
                })?;
            Ok(Json(json!({
                "hits": hits,
                "mode": mode,
                "source": "journal",
            })))
        }
        "memory" | "memories" | "items" => {
            let hits = state
                .engine
                .search_memory_items(&query.q, limit, mode)
                .map_err(|error| {
                    api_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "search",
                        error.to_string(),
                    )
                })?;
            Ok(Json(json!({
                "hits": hits,
                "mode": mode,
                "source": "memory",
            })))
        }
        other => Err(api_error(
            StatusCode::BAD_REQUEST,
            "invalid_search_source",
            format!("unknown search source `{other}` (expected journal or memory)"),
        )),
    }
}

async fn memory_oplog(
    State(state): State<Arc<DaemonState>>,
    Query(query): Query<MemoryQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let entries = state
        .engine
        .memory_oplog(query.limit.unwrap_or(100).min(1000))
        .map_err(|error| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "memory",
                error.to_string(),
            )
        })?;
    Ok(Json(json!({"entries": entries})))
}

async fn memory_delete(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let id = MemoryId::from_str(&id).map_err(|error| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_memory_id",
            error.to_string(),
        )
    })?;
    state
        .engine
        .forget(id)
        .map_err(|error| api_error(StatusCode::NOT_FOUND, "memory", error.to_string()))?;
    Ok(Json(json!({"deleted": true})))
}

#[derive(Debug, Deserialize)]
struct StartSwarmBody {
    goal: String,
    cwd: String,
    #[serde(default)]
    plan_model: Option<String>,
    #[serde(default)]
    critic_model: Option<String>,
    #[serde(default)]
    worker_model: Option<String>,
    #[serde(default)]
    max_parallel: Option<usize>,
    #[serde(default)]
    worktrees: Option<bool>,
}

async fn swarm_start(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<StartSwarmBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if body.goal.trim().is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "empty_goal",
            "swarm goal must not be empty",
        ));
    }
    let cwd = dunce::canonicalize(&body.cwd).map_err(|error| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_cwd",
            format!("workspace: {error}"),
        )
    })?;
    let mut policy = SwarmRoutingPolicy::default();
    if let Ok(settings) = load_settings() {
        policy.auto_routing = settings.swarm_auto_routing;
        policy.role_overrides.extend(settings.swarm_role_overrides);
    }
    if let Ok(Some(wo)) = get_workspace_override(&cwd) {
        policy.role_overrides.extend(wo.swarm_role_overrides);
    }
    if let Some(provider) = &state.provider {
        let ready = provider.ready_providers();
        if let Ok(catalog) = ProviderCatalog::builtin() {
            for entry in catalog.entries() {
                if ready.iter().any(|r| r == entry.provider.as_str()) {
                    for model in &entry.models {
                        if model.capability == fcode_provider::ModelCapability::Chat {
                            policy.ready_models.push(format!(
                                "{}/{}",
                                entry.provider.as_str(),
                                model.model
                            ));
                        }
                    }
                }
            }
        }
        for route in provider.custom_routes() {
            let p_name = route.split_once('/').map_or("", |(p, _)| p);
            if ready.iter().any(|r| r == p_name) {
                policy.ready_models.push(route);
            }
        }
    }
    if let Some(model) = body.plan_model {
        policy
            .role_overrides
            .insert("orchestrator".to_string(), model.clone());
        policy.role_overrides.insert("planner".to_string(), model);
    }
    if let Some(model) = body.critic_model {
        policy
            .role_overrides
            .insert("critic".to_string(), model.clone());
        policy.role_overrides.insert("reviewer".to_string(), model);
    }
    if let Some(model) = body.worker_model {
        policy.role_overrides.insert("coder".to_string(), model);
    }
    let mut config = resolve_swarm_config(SwarmConfig::default(), &policy);
    if let Some(max_parallel) = body.max_parallel {
        config.max_parallel = max_parallel.clamp(1, 4);
    }
    let worktrees = body.worktrees.unwrap_or(true);
    let engine = swarm_runtime::engine_for(
        state.engine.as_ref().clone(),
        state.swarm.clone(),
        state.read_only.clone(),
        swarm_runtime::SwarmEngineSetup {
            permissions: Some(std::sync::Arc::clone(&state.permissions)),
            plugins: Some(std::sync::Arc::clone(&state.plugins)),
            config,
            worktrees,
            cwd: &cwd,
        },
    )
    .map_err(|error| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "swarm",
            error.to_string(),
        )
    })?;
    let swarm = Arc::new(engine);
    let (id, handle) = swarm.start(body.goal, cwd);
    tokio::spawn(async move {
        match handle.await {
            Ok(Ok(report)) => {
                tracing::info!(run = %report.run_id, workers = report.workers.len(), "swarm completed");
            }
            Ok(Err(error)) => tracing::warn!(%error, "swarm failed"),
            Err(error) => tracing::warn!(%error, "swarm task failed"),
        }
    });
    Ok(Json(json!({"swarmId": id})))
}

async fn swarm_list(State(state): State<Arc<DaemonState>>) -> Json<Value> {
    Json(json!({"runs": state.swarm.list()}))
}

async fn swarm_view(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let id = SwarmId::from_str(&id).map_err(|error| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_swarm_id",
            error.to_string(),
        )
    })?;
    let view = state.swarm.get(id).ok_or_else(|| {
        api_error(
            StatusCode::NOT_FOUND,
            "swarm_not_found",
            "unknown swarm run",
        )
    })?;
    Ok(Json(json!(view)))
}

#[derive(Debug, Deserialize)]
struct SwarmEventsQuery {
    #[serde(default)]
    after_seq: Option<u64>,
}

async fn swarm_events(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Query(query): Query<SwarmEventsQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let id = SwarmId::from_str(&id).map_err(|error| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_swarm_id",
            error.to_string(),
        )
    })?;
    let view = state.swarm.get(id).ok_or_else(|| {
        api_error(
            StatusCode::NOT_FOUND,
            "swarm_not_found",
            "unknown swarm run",
        )
    })?;
    let after = query.after_seq.unwrap_or(0);
    let events = view
        .events
        .into_iter()
        .filter(|event| event.seq > after)
        .collect::<Vec<_>>();
    Ok(Json(json!({"events": events})))
}

async fn swarm_stream(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, (StatusCode, Json<Value>)> {
    let id = SwarmId::from_str(&id).map_err(|error| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_swarm_id",
            error.to_string(),
        )
    })?;
    // Subscribe before reading the replay snapshot so no event can fall
    // between the two operations.
    let receiver = state.swarm.subscribe(id).ok_or_else(|| {
        api_error(
            StatusCode::NOT_FOUND,
            "swarm_not_found",
            "unknown swarm run",
        )
    })?;
    let view = state.swarm.get(id).ok_or_else(|| {
        api_error(
            StatusCode::NOT_FOUND,
            "swarm_not_found",
            "unknown swarm run",
        )
    })?;
    let replay = view.events;
    let last = replay.last().map_or(0, |event| event.seq);
    let hub = state.swarm.clone();
    let stream = async_stream::stream! {
        for event in replay {
            yield Ok(swarm_sse(&event));
        }
        let mut receiver = receiver;
        let mut last = last;
        loop {
            match receiver.recv().await {
                Ok(event) if event.seq > last => {
                    last = event.seq;
                    yield Ok(swarm_sse(&event));
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    yield Ok(Event::default()
                        .event("lag")
                        .data(json!({"skipped": skipped}).to_string()));
                    if let Some(view) = hub.get(id) {
                        for event in view.events {
                            if event.seq > last {
                                last = event.seq;
                                yield Ok(swarm_sse(&event));
                            }
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    };
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    ))
}

fn swarm_sse(event: &SwarmEvent) -> Event {
    Event::default()
        .id(event.seq.to_string())
        .event("swarm")
        .data(serde_json::to_string(event).unwrap_or_else(|_| "{}".to_string()))
}

/// Bounded memory of turns whose durable terminal event a stream delivered.
///
/// Deltas are never journaled, so one can still be in flight after the stream
/// sent the authoritative `assistant_message` for the same turn (a client that
/// subscribes as a turn completes, a lag replay, or a backend task that
/// outlived its turn). Forwarding such a straggler would append text the client
/// already holds, so the stream drops deltas whose turn it has settled.
#[derive(Default)]
struct SettledTurns {
    ids: std::collections::VecDeque<fcode_protocol::TurnId>,
    /// Turn opened by the most recent durable user_message that has not been
    /// closed yet. An `Error` carries no turn id, so this is how the tracker
    /// knows which turn that error ended.
    current: Option<fcode_protocol::TurnId>,
}

/// Number of settled turns one stream remembers.
const SETTLED_TURN_MEMORY: usize = 64;

impl SettledTurns {
    /// Remembers the turn of a durable event that closes a turn.
    fn note(&mut self, event: &fcode_protocol::SessionEvent) {
        match &event.kind {
            fcode_protocol::SessionEventKind::UserMessage { turn_id, .. } => {
                self.current = Some(*turn_id);
            }
            fcode_protocol::SessionEventKind::AssistantMessage { turn_id, .. }
            | fcode_protocol::SessionEventKind::TurnCancelled { turn_id, .. }
            | fcode_protocol::SessionEventKind::TurnPaused { turn_id, .. } => {
                self.settle(*turn_id);
            }
            fcode_protocol::SessionEventKind::Error { .. } => {
                // An error ends the turn in flight. Without settling it, a
                // queued delta of the failed turn could reach the client
                // after the error and reopen a provisional answer.
                if let Some(turn_id) = self.current.take() {
                    self.settle(turn_id);
                }
            }
            _ => {}
        }
    }

    fn settle(&mut self, turn_id: fcode_protocol::TurnId) {
        self.current = None;
        if self.contains(turn_id) {
            return;
        }
        if self.ids.len() == SETTLED_TURN_MEMORY {
            self.ids.pop_front();
        }
        self.ids.push_back(turn_id);
    }

    /// Whether forwarding a delta for this turn would duplicate delivered text.
    fn contains(&self, turn_id: fcode_protocol::TurnId) -> bool {
        self.ids.contains(&turn_id)
    }
}

fn revalidate_remote_stream_device(state: &DaemonState, device_id: Option<&str>) -> bool {
    let Some(device_id) = device_id else {
        return true;
    };
    match crate::remote_api::recheck_active_device(state, device_id) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(
                ?error,
                device_id,
                "terminating paired-device stream after registry revalidation failed"
            );
            false
        }
    }
}

async fn session_stream(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Query(query): Query<SwarmEventsQuery>,
    device: Option<Extension<AuthenticatedDevice>>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, (StatusCode, Json<Value>)> {
    let session_id = fcode_protocol::SessionId::from_str(&id).map_err(|error| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_session_id",
            error.to_string(),
        )
    })?;
    let requested_after = query.after_seq.unwrap_or(0);
    // Subscribe first, then paginate the durable replay to the caught-up
    // watermark. A concurrent end/cancel batch can no longer be missed.
    let receiver = state.engine.subscribe();
    let engine = Arc::clone(&state.engine);
    let summary = engine
        .snapshot(session_id)
        .map_err(|error| api_error(StatusCode::NOT_FOUND, "session", error.to_string()))?
        .summary;
    // Normalize a cursor that is ahead of the journal (clients use a live-only
    // sentinel) to the captured tail. A raw sentinel would make the live filter
    // drop every durable event and make lag recovery re-read the same page
    // forever, because no sequence can exceed it.
    let after = requested_after.min(summary.last_seq);
    let remote_device_id = device
        .as_ref()
        .map(|Extension(device)| device.device_id.clone());
    let remote_stream = if let Some(Extension(device)) = device {
        let guard = state.register_remote_device_stream(&device.device_id);
        // Re-check the latest on-disk registry after subscribing so a revoke
        // racing with stream setup terminates immediately instead of serving
        // the revoked device.
        if let Err(error) = crate::remote_api::recheck_active_device(&state, &device.device_id) {
            drop(guard);
            return Err((
                error.status(),
                Json(json!({"code": error.code(), "message": error.message()})),
            ));
        }
        Some(guard)
    } else {
        None
    };
    let stream_state = Arc::clone(&state);
    let stream = async_stream::stream! {
        // Lazy, page-by-page replay through the captured watermark. No fixed
        // event cap and no gap between replay and the live subscription.
        let mut last = after;
        let mut cursor = after;
        // Check on-disk revocation periodically so a CLI revoke closes an idle
        // device stream even when the daemon is not notified directly.
        let mut revocation_check = tokio::time::interval(Duration::from_millis(500));
        revocation_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        revocation_check.tick().await;
        // Turns whose durable terminal event already reached this client. A live
        // delta for such a turn is stale: its text is already on the wire inside
        // the authoritative message, and forwarding it would duplicate text.
        let mut settled_turns = SettledTurns::default();
        while cursor < summary.last_seq {
            if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                return;
            }
            if !revalidate_remote_stream_device(&stream_state, remote_device_id.as_deref()) {
                return;
            }
            let page = match engine.events(session_id, cursor, 500) {
                Ok(page) => page,
                Err(error) => {
                    if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                        return;
                    }
                    yield Ok(Event::default()
                        .event("error")
                        .data(json!({"code": "replay_failed", "message": error.to_string()}).to_string()));
                    return;
                }
            };
            if page.is_empty() {
                if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                    return;
                }
                yield Ok(Event::default()
                    .event("error")
                    .data(json!({"code": "replay_gap", "message": "journal page is empty before the watermark"}).to_string()));
                return;
            }
            for event in page {
                if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                    return;
                }
                cursor = event.seq;
                if event.seq > last {
                    last = event.seq;
                    settled_turns.note(&event);
                    if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                        return;
                    }
                    yield Ok(session_sse(&event));
                }
            }
        }
        let mut receiver = receiver;
        loop {
            if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                return;
            }
            let received = match remote_stream.as_ref() {
                Some(guard) => loop {
                    tokio::select! {
                        () = guard.cancelled() => return,
                        _ = revocation_check.tick() => {
                            if !revalidate_remote_stream_device(
                                &stream_state,
                                remote_device_id.as_deref(),
                            ) {
                                return;
                            }
                        }
                        received = receiver.recv() => break received,
                    }
                },
                None => receiver.recv().await,
            };
            match received {
                Ok(EngineNotification::Event(update)) => {
                    if update.event.session_id == session_id && update.event.seq > last {
                        last = update.event.seq;
                        settled_turns.note(&update.event);
                        if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                            return;
                        }
                        yield Ok(session_sse(&update.event));
                    }
                }
                Ok(EngineNotification::EventBatch { events, .. }) => {
                    for event in events {
                        if event.session_id == session_id && event.seq > last {
                            last = event.seq;
                            settled_turns.note(&event);
                            if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                                return;
                            }
                            yield Ok(session_sse(&event));
                        }
                    }
                }
                Ok(EngineNotification::Delta {
                    session_id: delta_session,
                    turn_id,
                    text,
                    reasoning,
                }) => {
                    // A session match is not enough: a delta whose turn already
                    // reached this stream as a durable message is stale, and
                    // forwarding it would append text the client already has.
                    if delta_session == session_id && !settled_turns.contains(turn_id) {
                        if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                            return;
                        }
                        yield Ok(Event::default().event("delta").data(
                            json!({
                                "session_id": delta_session,
                                "turn_id": turn_id,
                                "text": text,
                                "reasoning": reasoning,
                            })
                            .to_string(),
                        ));
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                        return;
                    }
                    yield Ok(Event::default()
                        .event("lag")
                        .data(json!({"skipped": skipped}).to_string()));
                    // Catch up to the actual journal tail, not one page.
                    loop {
                        if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                            return;
                        }
                        if !revalidate_remote_stream_device(&stream_state, remote_device_id.as_deref())
                        {
                            return;
                        }
                        let page = match engine.events(session_id, last, 500) {
                            Ok(page) => page,
                            Err(error) => {
                                if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                                    return;
                                }
                                yield Ok(Event::default()
                                    .event("error")
                                    .data(json!({"code": "lag_replay_failed", "message": error.to_string()}).to_string()));
                                return;
                            }
                        };
                        if page.is_empty() {
                            break;
                        }
                        let mut advanced = false;
                        for event in page {
                            if event.seq > last {
                                last = event.seq;
                                advanced = true;
                                settled_turns.note(&event);
                                if remote_stream.as_ref().is_some_and(|guard| guard.is_cancelled()) {
                                    return;
                                }
                                yield Ok(session_sse(&event));
                            }
                        }
                        if !advanced {
                            // A page entirely at or below the watermark cannot
                            // make progress; re-reading it would spin a worker.
                            break;
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    };
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    ))
}

fn session_sse(event: &fcode_protocol::SessionEvent) -> Event {
    Event::default()
        .id(event.seq.to_string())
        .event("session")
        .data(serde_json::to_string(event).unwrap_or_else(|_| "{}".to_string()))
}

#[cfg(test)]
mod settled_turns_tests {
    use super::SettledTurns;
    use fcode_protocol::{EventId, SessionEvent, SessionEventKind, SessionId, TurnId};

    fn durable(kind: SessionEventKind) -> SessionEvent {
        SessionEvent {
            schema_version: 1,
            id: EventId::new(),
            session_id: SessionId::new(),
            seq: 1,
            at: jiff::Timestamp::now(),
            kind,
        }
    }

    #[test]
    fn an_error_settles_the_turn_in_flight() {
        // A stream that subscribed mid-turn replays the user_message and the
        // error before its live delta; without settling the failed turn here,
        // that queued delta would reopen a provisional answer after the error.
        let turn = TurnId::new();
        let mut settled = SettledTurns::default();
        settled.note(&durable(SessionEventKind::UserMessage {
            turn_id: turn,
            text: "go".to_string(),
        }));
        settled.note(&durable(SessionEventKind::Error {
            error: fcode_protocol::ProtocolError::new(
                fcode_protocol::ErrorCode::Internal,
                "backend exploded",
            ),
        }));
        assert!(
            settled.contains(turn),
            "the failed turn must count as settled"
        );
    }

    #[test]
    fn an_assistant_message_still_settles_its_own_turn() {
        let turn = TurnId::new();
        let mut settled = SettledTurns::default();
        settled.note(&durable(SessionEventKind::UserMessage {
            turn_id: turn,
            text: "go".to_string(),
        }));
        settled.note(&durable(SessionEventKind::AssistantMessage {
            turn_id: turn,
            text: "done".to_string(),
            reasoning: None,
            model: "m".to_string(),
            usage: None,
        }));
        assert!(settled.contains(turn));
    }

    #[test]
    fn an_error_without_a_turn_in_flight_settles_nothing() {
        let mut settled = SettledTurns::default();
        settled.note(&durable(SessionEventKind::Error {
            error: fcode_protocol::ProtocolError::new(
                fcode_protocol::ErrorCode::Internal,
                "startup failure",
            ),
        }));
        assert!(settled.ids.is_empty());
    }
}

#[cfg(test)]
mod memory_search_api_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tower::ServiceExt;

    struct DummyBackend;

    #[async_trait::async_trait]
    impl fcode_core::ModelBackend for DummyBackend {
        async fn complete(
            &self,
            _request: fcode_core::ModelRequest,
        ) -> Result<fcode_core::ModelReply, fcode_core::CoreError> {
            Ok(fcode_core::ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                attempts: 1,
            })
        }

        async fn step(
            &self,
            _request: fcode_core::ModelRequest,
        ) -> Result<fcode_core::ModelStep, fcode_core::CoreError> {
            Ok(fcode_core::ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
                attempts: 1,
            })
        }
    }

    fn test_state() -> (tempfile::TempDir, Arc<DaemonState>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let engine = fcode_core::SessionEngine::open(
            dir.path().join("memory-search-api.sqlite3"),
            Arc::new(DummyBackend),
        )
        .expect("engine");
        (dir, Arc::new(DaemonState::new(engine)))
    }

    async fn json_response(response: axum::response::Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    async fn put_memory_item(state: &Arc<DaemonState>, content: &str) {
        let app = router().with_state(state.clone());
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/memory")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"layer":"semantic","content":content}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, _body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn memory_search_mode_and_source_validation() {
        let (_dir, state) = test_state();
        put_memory_item(&state, "allocator leak note").await;

        // journal source (default) accepts hybrid mode
        let app = router().with_state(state.clone());
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/memory/search?q=allocator&mode=hybrid&source=journal")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["mode"], "hybrid");
        assert_eq!(body["source"], "journal");

        // memory/items source accepts local alias
        let app = router().with_state(state.clone());
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/memory/search?q=allocator&mode=local&source=memory")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["mode"], "hybrid");
        assert_eq!(body["source"], "memory");
        assert!(body["hits"].as_array().is_some_and(|hits| !hits.is_empty()));

        // invalid mode
        let app = router().with_state(state.clone());
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/memory/search?q=allocator&mode=bogus&source=memory")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "invalid_search_mode");

        // invalid source
        let app = router().with_state(state.clone());
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/memory/search?q=allocator&mode=hybrid&source=nope")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "invalid_search_source");
    }
}
