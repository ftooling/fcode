// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Vertical workbench discovery, declarative panel data, and per-session
//! vertical/mode activation.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use fcode_core::SessionOptions;
use fcode_mcp::McpServerConfig;
use fcode_plugin::{PluginModeDef, VerticalPackView, validate_panel_payload};
use fcode_protocol::SessionId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::permission::PermissionMode;
use crate::state::DaemonState;

/// Panel fetch output bound (shared wire contract v2).
pub const MAX_PANEL_JSON_BYTES: usize = fcode_plugin::MAX_PANEL_JSON_BYTES;
/// Panel command execution timeout.
pub const PANEL_FETCH_TIMEOUT: Duration = Duration::from_secs(15);
/// Maximum combined per-session appended system prompt bytes.
pub const MAX_SESSION_PROMPT_APPEND_BYTES: usize = 32 * 1024;

/// Stored vertical activation state for one session.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionVerticalState {
    /// Base per-session system prompt supplied at session creation.
    #[serde(default)]
    pub base_system_prompt: Option<String>,
    /// Active vertical id, when one is enabled.
    #[serde(default)]
    pub vertical_id: Option<String>,
    /// Owning plugin name.
    #[serde(default)]
    pub plugin: Option<String>,
    /// Active mode id.
    #[serde(default)]
    pub mode_id: Option<String>,
    /// Applied permission profile.
    #[serde(default)]
    pub permission_profile: Option<String>,
    /// Session permission mode before the first vertical activation.
    #[serde(default)]
    pub previous_permission: Option<String>,
    /// Effective appended system prompt.
    #[serde(default)]
    pub system_prompt_append: Option<String>,
    /// MCP bridge server names attached by the active vertical.
    #[serde(default)]
    pub bridge_names: Vec<String>,
}

/// Thread-safe per-session vertical registry.
#[derive(Debug, Default)]
pub struct VerticalRegistry {
    sessions: Mutex<BTreeMap<SessionId, SessionVerticalState>>,
}

impl VerticalRegistry {
    /// Create an empty registry.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Record the base system prompt for a newly created session.
    pub fn set_base(&self, session_id: SessionId, base: Option<String>) {
        let mut sessions = self.lock();
        let entry = sessions.entry(session_id).or_default();
        entry.base_system_prompt = base;
    }

    /// Read one session's vertical state.
    #[must_use]
    pub fn get(&self, session_id: SessionId) -> Option<SessionVerticalState> {
        self.lock().get(&session_id).cloned()
    }

    /// Replace one session's state.
    pub fn set(&self, session_id: SessionId, state: SessionVerticalState) {
        self.lock().insert(session_id, state);
    }

    /// Remove one session's state and return it.
    pub fn remove(&self, session_id: SessionId) -> Option<SessionVerticalState> {
        self.lock().remove(&session_id)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<SessionId, SessionVerticalState>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

pub struct VerticalApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl VerticalApiError {
    fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
            message: message.into(),
        }
    }

    fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code,
            message: message.into(),
        }
    }

    fn internal(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code,
            message: message.into(),
        }
    }

    fn bad_gateway(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            code,
            message: message.into(),
        }
    }
}

impl IntoResponse for VerticalApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({
                "ok": false,
                "code": self.code,
                "message": self.message,
            })),
        )
            .into_response()
    }
}

type VerticalResult = Result<Json<Value>, VerticalApiError>;

fn parse_session_id(value: &str) -> Result<SessionId, VerticalApiError> {
    SessionId::from_str(value)
        .map_err(|error| VerticalApiError::bad_request("invalid_session_id", error.to_string()))
}

fn permission_rank(mode: PermissionMode) -> u8 {
    match mode {
        PermissionMode::Ask | PermissionMode::Plan => 0,
        PermissionMode::AutoEdit => 1,
        PermissionMode::SwarmAuto => 2,
    }
}

fn permission_within_ceiling(requested: PermissionMode, ceiling: PermissionMode) -> bool {
    permission_rank(requested) <= permission_rank(ceiling)
}

fn parse_permission(value: &str) -> Result<PermissionMode, VerticalApiError> {
    value
        .parse::<PermissionMode>()
        .map_err(|error| VerticalApiError::bad_request("invalid_permission", error))
}

fn combined_prompt(
    base: Option<&str>,
    pack: &VerticalPackView,
    mode: Option<&PluginModeDef>,
) -> Result<Option<String>, VerticalApiError> {
    let mut parts: Vec<&str> = Vec::new();
    if let Some(base) = base.map(str::trim).filter(|value| !value.is_empty()) {
        parts.push(base);
    }
    if let Some(prompt) = Some(pack.system_prompt.trim()).filter(|value| !value.is_empty()) {
        parts.push(prompt);
    }
    if let Some(mode) = mode
        && let Some(prompt) =
            Some(mode.system_prompt_append.trim()).filter(|value| !value.is_empty())
    {
        parts.push(prompt);
    }
    if parts.is_empty() {
        return Ok(None);
    }
    let combined = parts.join("\n\n");
    if combined.len() > MAX_SESSION_PROMPT_APPEND_BYTES {
        return Err(VerticalApiError::bad_request(
            "system_prompt_too_long",
            format!("combined system prompt exceeds {MAX_SESSION_PROMPT_APPEND_BYTES} bytes"),
        ));
    }
    Ok(Some(combined))
}

fn validate_mode_capabilities(
    pack: &VerticalPackView,
    mode: &PluginModeDef,
) -> Result<(), VerticalApiError> {
    for required in &mode.required_capabilities {
        if !pack
            .capabilities
            .iter()
            .any(|capability| capability == required)
        {
            return Err(VerticalApiError::bad_request(
                "mode_capability_missing",
                format!(
                    "mode `{}` requires capability `{required}` which plugin `{}` does not declare",
                    mode.id, pack.plugin
                ),
            ));
        }
    }
    Ok(())
}

async fn list_verticals(State(state): State<Arc<DaemonState>>) -> Json<Value> {
    let runtime = state
        .plugins
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let packs = runtime.vertical_packs();
    let mut modes = Vec::new();
    let mut panels = Vec::new();
    for pack in &packs {
        for mode in &pack.modes {
            modes.push(json!({
                "vertical_id": pack.id,
                "plugin": pack.plugin,
                "mode": mode,
            }));
        }
        for panel in &pack.panels {
            panels.push(json!({
                "vertical_id": pack.id,
                "plugin": pack.plugin,
                "panel": panel,
            }));
        }
    }
    Json(json!({
        "schema_version": 1,
        "vertical_packs": packs,
        "modes": modes,
        "panels": panels,
    }))
}

#[derive(Debug, Deserialize)]
struct PanelQuery {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
}

fn bounded_payload_json(text: &str) -> Result<Value, VerticalApiError> {
    if text.len() > MAX_PANEL_JSON_BYTES {
        return Err(VerticalApiError::bad_gateway(
            "panel_payload_too_large",
            format!("panel payload exceeds {MAX_PANEL_JSON_BYTES} bytes"),
        ));
    }
    serde_json::from_str::<Value>(text.trim()).map_err(|error| {
        VerticalApiError::bad_gateway(
            "panel_payload_invalid_json",
            format!("panel payload is not valid JSON: {error}"),
        )
    })
}

fn sanitize_tool_segment(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "tool".to_string()
    } else {
        out
    }
}

fn namespaced_mcp_tool(raw: &str) -> Result<String, VerticalApiError> {
    if raw.starts_with("mcp__") {
        return Ok(raw.to_string());
    }
    if let Some((server, tool)) = raw.split_once(['.', ':', '/']) {
        return Ok(format!(
            "mcp__{}__{}",
            sanitize_tool_segment(server),
            sanitize_tool_segment(tool)
        ));
    }
    Err(VerticalApiError::bad_request(
        "invalid_mcp_tool",
        "source_mcp_tool must be a namespaced mcp__server__tool or server.tool reference",
    ))
}

async fn panel_data(
    State(state): State<Arc<DaemonState>>,
    AxumPath((vertical_id, panel_id)): AxumPath<(String, String)>,
    Query(query): Query<PanelQuery>,
) -> VerticalResult {
    let (pack, panel, command, allowed_commands) = {
        let runtime = state
            .plugins
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pack = runtime
            .find_vertical(&vertical_id)
            .ok_or_else(|| VerticalApiError::not_found("vertical_not_found", "unknown vertical"))?;
        let panel = pack
            .panels
            .iter()
            .find(|panel| panel.id == panel_id)
            .cloned()
            .ok_or_else(|| VerticalApiError::not_found("panel_not_found", "unknown panel"))?;
        let command =
            match &panel.source_command {
                Some(name) => Some(runtime.declared_command(&pack.plugin, name).map_err(
                    |error| {
                        VerticalApiError::internal("panel_command_unavailable", error.to_string())
                    },
                )?),
                None => None,
            };
        let mut allowed: std::collections::BTreeSet<String> = runtime
            .declared_command_names_for_plugin(&pack.plugin)
            .into_iter()
            .map(|name| name.trim().trim_start_matches('/').to_ascii_lowercase())
            .collect();
        for mode in &pack.modes {
            allowed.insert(
                mode.slash_command
                    .trim_start_matches('/')
                    .to_ascii_lowercase(),
            );
        }
        (pack, panel, command, allowed)
    };

    let session_id = query
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(parse_session_id)
        .transpose()?;

    let payload = if let Some(command) = command {
        let workspace = panel_workspace(&state, &query, session_id)?;
        let args = Vec::new();
        let output = crate::plugins_api::run_plugin_command_bounded(
            command,
            workspace,
            args,
            MAX_PANEL_JSON_BYTES,
            PANEL_FETCH_TIMEOUT,
        )
        .await
        .map_err(|error| VerticalApiError::bad_gateway("panel_command_failed", error))?;
        bounded_payload_json(&output)?
    } else if let Some(tool) = &panel.source_mcp_tool {
        let session_id = session_id.ok_or_else(|| {
            VerticalApiError::bad_request(
                "session_required",
                "panel using source_mcp_tool requires a session_id query parameter",
            )
        })?;
        let namespaced = namespaced_mcp_tool(tool)?;
        let permission = state.permissions.mode(session_id);
        let policy = state.policies.get(session_id);
        let non_interactive = policy
            .runtime_mode
            .is_some_and(crate::session_policy::RuntimeMode::is_non_interactive)
            || permission != PermissionMode::Ask;
        if !non_interactive
            && !state
                .mcp
                .is_tool_trusted_after_discovery(session_id, &namespaced)
                .await
        {
            return Err(VerticalApiError::bad_request(
                "mcp_trust_required",
                "panel MCP tool is untrusted in an approval-required session",
            ));
        }
        let output = state
            .mcp
            .call_tool_direct(session_id, &namespaced, json!({}))
            .await
            .map_err(|error| VerticalApiError::bad_gateway("panel_mcp_failed", error))?;
        bounded_payload_json(&output)?
    } else if panel.kind == "action_bar" {
        let actions: Vec<Value> = panel
            .actions
            .iter()
            .map(|action| {
                json!({
                    "id": action.id,
                    "label": action.label,
                    "command": action.command,
                    "args": action.args,
                })
            })
            .collect();
        json!({
            "schema_version": 1,
            "kind": "action_bar",
            "actions": actions,
        })
    } else {
        return Err(VerticalApiError::internal(
            "panel_source_missing",
            "panel declares no data source",
        ));
    };

    validate_panel_payload(&panel.kind, &payload).map_err(|error| {
        VerticalApiError::bad_gateway("panel_payload_invalid", error.to_string())
    })?;
    let payload = if panel.kind == "action_bar" {
        let mut filtered = payload;
        if let Some(actions) = filtered.get_mut("actions").and_then(Value::as_array_mut) {
            actions.retain(|action| {
                action["command"]
                    .as_str()
                    .map(|command| {
                        let needle = command.trim().trim_start_matches('/').to_ascii_lowercase();
                        allowed_commands.contains(&needle)
                    })
                    .unwrap_or(false)
            });
        }
        filtered
    } else {
        payload
    };

    Ok(Json(json!({
        "ok": true,
        "schema_version": 1,
        "vertical_id": pack.id,
        "plugin": pack.plugin,
        "panel": panel,
        "data": payload,
    })))
}

fn canonical_workspace(raw: &Path, subject: &str) -> Result<PathBuf, VerticalApiError> {
    let workspace = dunce::canonicalize(raw).map_err(|error| {
        VerticalApiError::bad_request(
            "invalid_workspace",
            format!("invalid workspace cwd: {error}"),
        )
    })?;
    if !workspace.is_dir() {
        return Err(VerticalApiError::bad_request(
            "invalid_workspace",
            "workspace cwd is not a directory",
        ));
    }
    let config_root = fcode_provider::config_store::config_dir();
    if let Ok(config_root) = dunce::canonicalize(&config_root)
        && workspace.starts_with(&config_root)
    {
        return Err(VerticalApiError::bad_request(
            "workspace_not_allowed",
            format!("{subject} cannot run inside the fcode config directory"),
        ));
    }
    let data_root = crate::schedule::data_dir();
    if let Ok(data_root) = dunce::canonicalize(&data_root)
        && workspace.starts_with(&data_root)
    {
        return Err(VerticalApiError::bad_request(
            "workspace_not_allowed",
            format!("{subject} cannot run inside the fcode data directory"),
        ));
    }
    Ok(workspace)
}

fn session_workspace_cwd(
    state: &DaemonState,
    session_id: SessionId,
) -> Result<PathBuf, VerticalApiError> {
    let snapshot = state
        .engine
        .snapshot(session_id)
        .map_err(|error| VerticalApiError::not_found("session_not_found", error.to_string()))?;
    canonical_workspace(Path::new(&snapshot.summary.cwd), "vertical MCP bridges")
}

fn panel_workspace(
    state: &DaemonState,
    query: &PanelQuery,
    session_id: Option<SessionId>,
) -> Result<PathBuf, VerticalApiError> {
    let session_cwd = match session_id {
        Some(session_id) => Some(
            state
                .engine
                .snapshot(session_id)
                .map(|snapshot| PathBuf::from(snapshot.summary.cwd))
                .map_err(|error| {
                    VerticalApiError::not_found("session_not_found", error.to_string())
                })?,
        ),
        None => None,
    };
    let raw = if let Some(cwd) = query
        .cwd
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        let requested = dunce::canonicalize(cwd).map_err(|error| {
            VerticalApiError::bad_request(
                "invalid_workspace",
                format!("invalid workspace cwd: {error}"),
            )
        })?;
        if let Some(session_cwd) = &session_cwd {
            let canonical_session =
                dunce::canonicalize(session_cwd).unwrap_or_else(|_| session_cwd.clone());
            if requested != canonical_session {
                return Err(VerticalApiError::bad_request(
                    "workspace_mismatch",
                    "panel cwd must match the session workspace",
                ));
            }
        }
        requested
    } else if let Some(session_cwd) = session_cwd {
        session_cwd
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    };
    canonical_workspace(&raw, "panel commands")
}

#[derive(Debug, Deserialize, Default)]
pub struct ActivateVerticalBody {
    #[serde(default)]
    vertical: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    slash_command: Option<String>,
    #[serde(default)]
    clear: bool,
}

fn bridge_configs(
    pack: &VerticalPackView,
    default_trusted: bool,
    cwd: Option<&Path>,
) -> Vec<McpServerConfig> {
    let cwd = cwd.map(|path| path.to_string_lossy().into_owned());
    pack.mcp_bridges
        .iter()
        .map(|bridge| McpServerConfig {
            name: bridge.name.clone(),
            transport: "stdio".to_string(),
            command: bridge.command.clone(),
            args: bridge.args.clone(),
            cwd: cwd.clone(),
            env: Default::default(),
            url: None,
            headers: Default::default(),
            bearer_token: None,
            timeout_ms: None,
            enabled: true,
            trusted: Some(default_trusted),
            disabled_tools: Vec::new(),
        })
        .collect()
}

/// Resolve and activate a vertical/mode for one session. Shared by the session
/// creation path and `POST /api/v1/sessions/{id}/vertical`.
pub async fn activate_vertical_for_session(
    state: &Arc<DaemonState>,
    session_id: SessionId,
    body: ActivateVerticalBody,
) -> Result<Value, VerticalApiError> {
    let existing = state.verticals.get(session_id);
    let base = existing
        .as_ref()
        .and_then(|entry| entry.base_system_prompt.clone());
    if body.clear {
        let previous_permission = existing
            .as_ref()
            .and_then(|entry| entry.previous_permission.clone());
        let previous_bridges = existing.map(|entry| entry.bridge_names).unwrap_or_default();
        state
            .mcp
            .disconnect_server_names(session_id, &previous_bridges)
            .await;
        let mut options = state.engine.session_options(session_id);
        options.system_prompt_append = base.clone();
        state
            .engine
            .configure_session(session_id, options)
            .map_err(|error| VerticalApiError::not_found("session_not_found", error.to_string()))?;
        if let Some(previous) = previous_permission
            && let Ok(mode) = previous.parse::<PermissionMode>()
        {
            state.permissions.set(session_id, mode);
        }
        let next = SessionVerticalState {
            base_system_prompt: base.clone(),
            system_prompt_append: base,
            ..SessionVerticalState::default()
        };
        state.verticals.set(session_id, next.clone());
        return Ok(json!({
            "ok": true,
            "session_id": session_id.to_string(),
            "vertical": null,
            "mode": null,
            "state": next,
            "permission_mode": state.permissions.mode(session_id).as_str(),
            "mcp": state.mcp.session_view(session_id),
        }));
    }

    let (pack, mode) = {
        let runtime = state
            .plugins
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(slash) = body
            .slash_command
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            runtime
                .find_mode_by_slash_command(slash)
                .map(|(pack, mode)| (pack, Some(mode)))
                .ok_or_else(|| {
                    VerticalApiError::not_found(
                        "mode_not_found",
                        format!("unknown vertical slash command `{slash}`"),
                    )
                })?
        } else if let Some(vertical) = body
            .vertical
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            let pack = runtime.find_vertical(vertical).ok_or_else(|| {
                VerticalApiError::not_found(
                    "vertical_not_found",
                    format!("unknown vertical `{vertical}`"),
                )
            })?;
            let mode_name = body
                .mode
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .or_else(|| pack.default_mode.clone());
            let mode = match mode_name {
                Some(name) => Some(
                    runtime
                        .find_vertical_mode(&pack.id, &name)
                        .map(|(_, mode)| mode)
                        .ok_or_else(|| {
                            VerticalApiError::bad_request(
                                "mode_not_found",
                                format!("unknown mode `{name}` for vertical `{}`", pack.id),
                            )
                        })?,
                ),
                None => None,
            };
            (pack, mode)
        } else if let Some(mode_name) = body
            .mode
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            let needle = mode_name.trim_start_matches('/');
            let found = runtime.vertical_packs().into_iter().find_map(|pack| {
                pack.modes
                    .iter()
                    .find(|mode| {
                        mode.id.eq_ignore_ascii_case(needle)
                            || mode
                                .slash_command
                                .trim_start_matches('/')
                                .eq_ignore_ascii_case(needle)
                    })
                    .cloned()
                    .map(|mode| (pack, Some(mode)))
            });
            found.ok_or_else(|| {
                VerticalApiError::not_found(
                    "mode_not_found",
                    format!("unknown vertical mode `{mode_name}`"),
                )
            })?
        } else {
            return Err(VerticalApiError::bad_request(
                "vertical_required",
                "vertical, mode, or slash_command is required",
            ));
        }
    };

    if let Some(mode) = &mode {
        validate_mode_capabilities(&pack, mode)?;
    }
    let combined = combined_prompt(base.as_deref(), &pack, mode.as_ref())?;
    let permission_profile = mode.as_ref().map(|mode| mode.permission_profile.clone());
    let parsed_permission = permission_profile
        .as_deref()
        .map(parse_permission)
        .transpose()?;
    let policy = state.policies.get(session_id);
    if let (Some(requested), Some(runtime_mode)) = (parsed_permission, policy.runtime_mode)
        && !permission_within_ceiling(requested, runtime_mode.permission_mode())
    {
        return Err(VerticalApiError::bad_request(
            "permission_profile_denied",
            format!(
                "mode permission profile `{}` exceeds runtime mode `{}`",
                requested.as_str(),
                runtime_mode.as_str()
            ),
        ));
    }
    let default_trusted = policy.trust_mcp;
    let bridge_cwd = if pack.mcp_bridges.is_empty() {
        None
    } else {
        Some(session_workspace_cwd(state, session_id)?)
    };
    let configs = bridge_configs(&pack, default_trusted, bridge_cwd.as_deref());
    if !configs.is_empty()
        && policy.runtime_mode == Some(crate::session_policy::RuntimeMode::ApprovalRequired)
        && !default_trusted
    {
        return Err(VerticalApiError::bad_request(
            "mcp_trust_required",
            "vertical stdio MCP bridges require trust_mcp=true in approval-required runtime mode",
        ));
    }

    let mut options: SessionOptions = state.engine.session_options(session_id);
    options.system_prompt_append = combined.clone();
    state
        .engine
        .configure_session(session_id, options)
        .map_err(|error| VerticalApiError::not_found("session_not_found", error.to_string()))?;

    let previous_permission = existing
        .as_ref()
        .and_then(|entry| entry.previous_permission.clone())
        .or_else(|| {
            existing
                .as_ref()
                .filter(|entry| entry.vertical_id.is_none())
                .map(|_| state.permissions.mode(session_id).as_str().to_string())
        });
    if let Some(parsed) = parsed_permission {
        state.permissions.set(session_id, parsed);
    }

    let next_bridge_names: Vec<String> = pack
        .mcp_bridges
        .iter()
        .map(|bridge| bridge.name.clone())
        .collect();
    let previous_bridge_names = existing.map(|entry| entry.bridge_names).unwrap_or_default();
    let stale_bridges: Vec<String> = previous_bridge_names
        .into_iter()
        .filter(|name| !next_bridge_names.contains(name))
        .collect();
    state
        .mcp
        .disconnect_server_names(session_id, &stale_bridges)
        .await;
    let mut mcp_error: Option<String> = None;
    if !configs.is_empty()
        && let Err(error) = state
            .mcp
            .connect_servers(session_id, &configs, default_trusted, false)
            .await
    {
        mcp_error = Some(error);
    }

    let next = SessionVerticalState {
        base_system_prompt: base,
        vertical_id: Some(pack.id.clone()),
        plugin: Some(pack.plugin.clone()),
        mode_id: mode.as_ref().map(|mode| mode.id.clone()),
        permission_profile,
        previous_permission,
        system_prompt_append: combined,
        bridge_names: next_bridge_names,
    };
    state.verticals.set(session_id, next.clone());

    Ok(json!({
        "ok": true,
        "session_id": session_id.to_string(),
        "vertical": pack,
        "mode": mode,
        "state": next,
        "permission_mode": state.permissions.mode(session_id).as_str(),
        "mcp": state.mcp.session_view(session_id),
        "mcp_error": mcp_error,
    }))
}

async fn get_session_vertical(
    State(state): State<Arc<DaemonState>>,
    AxumPath(id): AxumPath<String>,
) -> VerticalResult {
    let session_id = parse_session_id(&id)?;
    state
        .engine
        .snapshot(session_id)
        .map_err(|error| VerticalApiError::not_found("session_not_found", error.to_string()))?;
    let session_state = state.verticals.get(session_id).unwrap_or_default();
    let (pack, mode) = {
        let runtime = state
            .plugins
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pack = session_state
            .vertical_id
            .as_deref()
            .and_then(|id| runtime.find_vertical(id));
        let mode = match (&pack, session_state.mode_id.as_deref()) {
            (Some(pack), Some(mode_id)) => runtime
                .find_vertical_mode(&pack.id, mode_id)
                .map(|(_, mode)| mode),
            _ => None,
        };
        (pack, mode)
    };
    Ok(Json(json!({
        "ok": true,
        "session_id": session_id.to_string(),
        "vertical": pack,
        "mode": mode,
        "state": session_state,
        "permission_mode": state.permissions.mode(session_id).as_str(),
        "mcp": state.mcp.session_view(session_id),
    })))
}

async fn set_session_vertical(
    State(state): State<Arc<DaemonState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ActivateVerticalBody>,
) -> VerticalResult {
    let session_id = parse_session_id(&id)?;
    state
        .engine
        .snapshot(session_id)
        .map_err(|error| VerticalApiError::not_found("session_not_found", error.to_string()))?;
    let value = activate_vertical_for_session(&state, session_id, body).await?;
    Ok(Json(value))
}

/// Build the vertical workbench router.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/verticals", get(list_verticals))
        .route("/api/v1/verticals/{id}/panels/{panel_id}", get(panel_data))
        .route(
            "/api/v1/sessions/{id}/vertical",
            get(get_session_vertical).post(set_session_vertical),
        )
}

/// Public constructor used by the HTTP session-creation path.
#[must_use]
pub fn create_activation(
    vertical: Option<String>,
    mode: Option<String>,
) -> Option<ActivateVerticalBody> {
    if vertical.as_deref().map(str::trim).is_none_or(str::is_empty)
        && mode.as_deref().map(str::trim).is_none_or(str::is_empty)
    {
        return None;
    }
    Some(ActivateVerticalBody {
        vertical,
        mode,
        slash_command: None,
        clear: false,
    })
}
