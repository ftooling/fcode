// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! HTTP API for discovering, inspecting and managing Cordis plugins.

use std::path::{Path as FsPath, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use tokio::io::AsyncReadExt;

use crate::config_raw::ConfigRoots;
use crate::state::DaemonState;

type ApiResult = Result<Json<Value>, ApiError>;

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn internal(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({ "ok": false, "error": self.message })),
        )
            .into_response()
    }
}

fn plugins_root() -> PathBuf {
    fcode_provider::config_store::config_dir().join("plugins")
}

/// The on-disk `<repo-or-exe>/examples/plugins` directory, when it exists.
fn examples_plugins_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let candidate = parent.join("examples").join("plugins");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    let candidate = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("plugins");
    if candidate.is_dir() {
        return Some(candidate);
    }
    None
}

/// One plugin manifest that passed the shared reader and file validation,
/// waiting to be registered.
struct DiscoveredRecord {
    manifest: fcode_plugin::PluginManifest,
    root: PathBuf,
    scope: &'static str,
}

/// Discover plugins from built-in examples and the user config scope, then
/// start everything that was registered.
///
/// Enabled state comes from the single `plugins-enabled.json` file shared with
/// the CLI. Built-in example plugins are always enabled; user plugins are
/// enabled exactly when the file lists their name. Workspace plugins under
/// `<workspace>/.fcode/plugins/` are listed by discovery with the reason that
/// they are not started yet, and are never loaded here.
pub fn discover_and_load_runtime() -> fcode_plugin::CordisRuntime {
    discover_and_load_runtime_in(&plugins_root(), &crate::extensions::plugin_state_path())
}

/// Runtime-loading variant with explicit plugin root and enabled-state file,
/// so tests and embedded hosts never touch the real config directory.
fn discover_and_load_runtime_in(
    user_root: &FsPath,
    state_path: &FsPath,
) -> fcode_plugin::CordisRuntime {
    let enable_state = crate::extensions::load_plugin_enable_state(state_path);
    let plugins_json = plugins_json_path_for_state(state_path);
    let mut runtime = fcode_plugin::CordisRuntime::new();

    // (root, scope). Later entries override earlier ones by manifest name.
    let mut sources: Vec<(PathBuf, &'static str)> = Vec::new();
    if let Some(dir) = examples_plugins_dir() {
        sources.push((dir, "builtin"));
    }
    sources.push((user_root.to_path_buf(), "user"));

    // Collect every manifest, keeping the LAST registration of a given name.
    // The scan order ends with the user root, so a user plugin always wins a
    // name clash with a bundled example.
    let mut records: Vec<DiscoveredRecord> = Vec::new();
    for (root, scope) in sources {
        if !root.is_dir() {
            continue;
        }
        let entries = match std::fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(err) => {
                tracing::warn!(%err, path = %root.display(), "cannot read plugin directory");
                continue;
            }
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let dir = entry.path();
            let manifest_path = dir.join("fcode-plugin.toml");
            let raw = match fcode_plugin::read_plugin_manifest(&manifest_path) {
                Ok(raw) => raw,
                Err(fcode_plugin::PluginError::Io(err))
                    if err.kind() == std::io::ErrorKind::NotFound =>
                {
                    continue;
                }
                Err(err) => {
                    tracing::warn!(%err, path = %manifest_path.display(), "cannot read plugin manifest");
                    continue;
                }
            };
            let manifest = match fcode_plugin::parse_manifest(&raw) {
                Ok(manifest) => manifest,
                Err(err) => {
                    tracing::warn!(%err, path = %manifest_path.display(), "invalid plugin manifest");
                    continue;
                }
            };
            if let Err(err) = fcode_plugin::validate_plugin_files(&manifest, &dir) {
                tracing::warn!(%err, path = %manifest_path.display(), "plugin file validation failed");
                continue;
            }
            let name = manifest.name.clone();
            records.retain(|record| record.manifest.name != name);
            records.push(DiscoveredRecord {
                manifest,
                root: dir,
                scope,
            });
        }
    }

    for record in records {
        // Bundled examples use the built-in toggle file (`plugins.json`),
        // where a missing entry means enabled. User plugins are enabled
        // exactly when the single state file shared with the CLI lists their
        // name. Workspace plugins are never loaded here.
        let enabled = if record.scope == "builtin" {
            crate::extensions::builtin_feature_enabled(&plugins_json, &record.manifest.name)
        } else {
            enable_state.enables(record.scope, &record.manifest.name)
        };
        runtime.register(record.manifest, record.root, record.scope, enabled);
    }

    if let Err(err) = runtime.start_all() {
        tracing::warn!(%err, "one or more plugins failed to start");
    }

    runtime
}

/// A single JSON object describing everything the runtime currently exposes.
fn overview(runtime: &fcode_plugin::CordisRuntime, plugins_json: &FsPath) -> Value {
    json!({
        "snapshot": runtime.snapshot(),
        "builtin_plugins": [
            crate::extensions::builtin_swarm_plugin(plugins_json),
            crate::extensions::builtin_workspace_instructions_plugin(plugins_json),
        ],
        "commands": runtime.registered_commands_detailed().into_iter()
            .map(|(plugin, definition)| json!({
                "name": format!("/{}", definition.name.trim_start_matches('/')),
                "plugin": plugin,
                "description": definition.description,
                "args": definition.args,
                "definition": definition,
            }))
            .collect::<Vec<_>>(),
        "tools": runtime.registered_tools().into_iter()
            .map(|(name, definition)| json!({ "name": name, "definition": definition }))
            .collect::<Vec<_>>(),
        "triggers": runtime.registered_triggers().into_iter()
            .map(|(name, definition)| json!({ "name": name, "definition": definition }))
            .collect::<Vec<_>>(),
        "mcp_bridges": runtime.registered_mcp_bridges().into_iter()
            .map(|(name, definition)| json!({ "name": name, "definition": definition }))
            .collect::<Vec<_>>(),
        "ui_schemas": runtime.registered_ui_schemas().into_iter()
            .map(|(name, schema)| json!({ "name": name, "schema": schema }))
            .collect::<Vec<_>>(),
        "vertical_packs": runtime.vertical_packs(),
        "services": format!("{:?}", runtime.service_registry()),
    })
}

fn root_path_of(runtime: &fcode_plugin::CordisRuntime, name: &str) -> Option<PathBuf> {
    runtime
        .snapshot()
        .plugins
        .into_iter()
        .find(|plugin| plugin.name == name)
        .map(|plugin| PathBuf::from(plugin.path))
}

async fn list_plugins(
    State(state): State<Arc<DaemonState>>,
    roots: Option<Extension<ConfigRoots>>,
) -> Json<Value> {
    let roots = ConfigRoots::resolve(roots);
    let runtime = lock_plugins_read(&state);
    let mut body = overview(&runtime, &roots.plugins_file);
    // An installed user plugin stays off until it is enabled (on earlier
    // releases the daemon started every user-root plugin regardless of this
    // state). Tell the caller how to turn one on.
    let off: Vec<String> = runtime
        .snapshot()
        .plugins
        .iter()
        .filter(|plugin| plugin.scope == "user" && !plugin.enabled)
        .map(|plugin| plugin.name.clone())
        .collect();
    if !off.is_empty() {
        body["how_to_enable"] = json!({
            "plugins": off,
            "hint": "run `fcode plugins enable <name>` or POST /api/v1/plugins/<name>/enable",
        });
    }
    Json(body)
}

#[derive(Debug, Deserialize)]
struct CreateBody {
    name: String,
    #[serde(default = "default_template")]
    template: String,
}

fn default_template() -> String {
    "statusline".to_string()
}

fn lock_plugins_read(
    state: &DaemonState,
) -> std::sync::RwLockReadGuard<'_, fcode_plugin::CordisRuntime> {
    state
        .plugins
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The one `plugins-enabled.json` shared with the CLI: it lives next to the
/// plugins root the router was built with.
fn plugin_state_path_for(root: &FsPath) -> PathBuf {
    root.parent()
        .map(|parent| parent.join("plugins-enabled.json"))
        .unwrap_or_else(crate::extensions::plugin_state_path)
}

/// The `plugins.json` built-in toggle file next to an enabled-state file.
fn plugins_json_path_for_state(state_path: &FsPath) -> PathBuf {
    state_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.join("plugins.json"))
        .unwrap_or_else(crate::extensions::plugins_json_path)
}

/// The `plugins.json` built-in toggle file next to the plugins root.
fn plugins_json_path_for(root: &FsPath) -> PathBuf {
    plugins_json_path_for_state(&plugin_state_path_for(root))
}

fn lock_plugins_write(
    state: &DaemonState,
) -> std::sync::RwLockWriteGuard<'_, fcode_plugin::CordisRuntime> {
    state
        .plugins
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

async fn create_plugin(
    State(state): State<Arc<DaemonState>>,
    Extension(root): Extension<PathBuf>,
    Json(body): Json<CreateBody>,
) -> ApiResult {
    let template = match body.template.trim().to_ascii_lowercase().as_str() {
        "command" | "statusline" => "statusline",
        "middleware" => "middleware",
        _ => "tool",
    };
    let path = fcode_plugin::scaffold_plugin(&root, &body.name, template)
        .map_err(|err| ApiError::bad_request(err.to_string()))?;

    let raw = std::fs::read_to_string(path.join("fcode-plugin.toml"))
        .map_err(|err| ApiError::internal(err.to_string()))?;
    let manifest =
        fcode_plugin::parse_manifest(&raw).map_err(|err| ApiError::bad_request(err.to_string()))?;

    let snapshot = {
        let mut runtime = lock_plugins_write(&state);
        // `docs/PLUGIN_SDK.md` documents `plugins create` as loading the plugin
        // immediately, so creation of a user-scope plugin enables it at once.
        // Save first while holding the runtime lock, so a failed save leaves
        // the runtime untouched and concurrent transitions stay serialized.
        crate::extensions::persist_plugin_enabled(&plugin_state_path_for(&root), &body.name, true)
            .map_err(|err| ApiError::internal(err.to_string()))?;
        runtime.register(manifest, path.clone(), "user", true);
        if let Err(err) = runtime.start_all() {
            tracing::warn!(%err, "scaffolded plugin failed to start");
        }
        runtime.snapshot()
    };

    Ok(Json(json!({
        "ok": true,
        "path": path,
        "snapshot": snapshot,
    })))
}

/// Refuse a request for a workspace-scoped plugin with the same reason the
/// CLI and discovery list surfaces use, before touching enabled state.
/// Returns the plugin root, current enabled flag and scope.
fn ensure_toggleable_plugin(
    runtime: &fcode_plugin::CordisRuntime,
    name: &str,
) -> Result<(PathBuf, bool, String), ApiError> {
    let Some(plugin) = runtime
        .snapshot()
        .plugins
        .into_iter()
        .find(|plugin| plugin.name == name)
    else {
        return Err(ApiError::not_found(format!(
            "plugin resource not found: {name}"
        )));
    };
    if plugin.scope == "workspace" {
        return Err(ApiError::bad_request(
            crate::extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON,
        ));
    }
    Ok((PathBuf::from(plugin.path), plugin.enabled, plugin.scope))
}

/// Read, parse and file-validate the plugin manifest on disk with the same
/// reader and message the CLI discovery path uses.
fn read_validated_manifest(
    name: &str,
    plugin_root: &FsPath,
) -> Result<fcode_plugin::PluginManifest, ApiError> {
    let manifest_path = plugin_root.join("fcode-plugin.toml");
    let invalid = |error: fcode_plugin::PluginError| {
        ApiError::bad_request(format!(
            "plugin `{name}` has an invalid manifest at {}: {error}",
            crate::extensions::display_path(&manifest_path)
        ))
    };
    let raw = fcode_plugin::read_plugin_manifest(&manifest_path).map_err(invalid)?;
    let manifest = fcode_plugin::parse_manifest(&raw).map_err(invalid)?;
    fcode_plugin::validate_plugin_files(&manifest, plugin_root).map_err(invalid)?;
    Ok(manifest)
}

/// Persist a toggle in the file that owns its scope: `plugins.json` for
/// built-ins and `plugins-enabled.json` for user plugins.
fn persist_plugin_toggle(
    root: &FsPath,
    name: &str,
    enabled: bool,
    scope: &str,
) -> Result<(), String> {
    if scope == "builtin" {
        crate::extensions::persist_builtin_plugin_enabled(
            &plugins_json_path_for(root),
            name,
            enabled,
        )
    } else {
        crate::extensions::persist_plugin_enabled(&plugin_state_path_for(root), name, enabled)
    }
}

async fn enable_plugin(
    State(state): State<Arc<DaemonState>>,
    Path(name): Path<String>,
    Extension(root): Extension<PathBuf>,
) -> ApiResult {
    let mut runtime = lock_plugins_write(&state);
    let (plugin_root, was_enabled, scope) = ensure_toggleable_plugin(&runtime, &name)?;
    let manifest = read_validated_manifest(&name, &plugin_root)?;
    let registered = runtime
        .registered_manifest(&name)
        .cloned()
        .ok_or_else(|| ApiError::not_found(format!("plugin resource not found: {name}")))?;
    if manifest.name != name {
        return Err(ApiError::bad_request(format!(
            "plugin `{name}` manifest now declares name `{}`; reload or reinstall it before enabling",
            manifest.name
        )));
    }
    if manifest != registered {
        return Err(ApiError::bad_request(format!(
            "plugin `{name}` manifest changed since the daemon loaded it; reload it before enabling"
        )));
    }
    runtime
        .check_enable(&name)
        .map_err(|err| ApiError::internal(err.to_string()))?;
    // Persist first under the runtime lock so a failed save leaves the
    // runtime unchanged and concurrent transitions stay serialized.
    persist_plugin_toggle(&root, &name, true, &scope)
        .map_err(|err| ApiError::internal(err.to_string()))?;
    if let Err(err) = runtime.enable(&name) {
        persist_plugin_toggle(&root, &name, was_enabled, &scope).map_err(|rollback| {
            ApiError::internal(format!("{err}; restoring plugin state failed: {rollback}"))
        })?;
        return Err(ApiError::internal(err.to_string()));
    }
    let snapshot = runtime.snapshot();
    Ok(Json(json!({ "ok": true, "snapshot": snapshot })))
}

/// Whether the user plugin root still holds a directory or manifest for
/// `name`, including a broken manifest or a repository-named directory whose
/// manifest declares `name`.
fn user_plugin_entry_present(root: &FsPath, name: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(root) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let file_name = entry.file_name();
        if file_name.to_string_lossy().starts_with('.') {
            return false;
        }
        let dir = entry.path();
        if !dir.is_dir() {
            return false;
        }
        if file_name.to_string_lossy().as_ref() == name {
            return true;
        }
        let manifest_path = dir.join("fcode-plugin.toml");
        fcode_plugin::read_plugin_manifest(&manifest_path)
            .ok()
            .and_then(|text| crate::extensions::declared_manifest_name(&text))
            .is_some_and(|declared| declared == name)
    })
}

async fn disable_plugin(
    State(state): State<Arc<DaemonState>>,
    Path(name): Path<String>,
    Extension(root): Extension<PathBuf>,
) -> ApiResult {
    let mut runtime = lock_plugins_write(&state);
    let state_path = plugin_state_path_for(&root);
    let stored_user_name = crate::extensions::load_plugin_enable_state(&state_path)
        .enabled_names
        .iter()
        .any(|entry| entry == &name);
    let target = runtime
        .snapshot()
        .plugins
        .into_iter()
        .find(|plugin| plugin.name == name);
    match target {
        Some(plugin) if plugin.scope == "user" => {
            persist_plugin_toggle(&root, &name, false, &plugin.scope)
                .map_err(|err| ApiError::internal(err.to_string()))?;
            runtime
                .disable(&name)
                .map_err(|err| ApiError::internal(err.to_string()))?;
            let snapshot = runtime.snapshot();
            Ok(Json(json!({ "ok": true, "snapshot": snapshot })))
        }
        Some(plugin) if plugin.scope == "workspace" => {
            // A stored user name must be cleared before the workspace-only
            // refusal, so removing or breaking a user plugin never leaves a
            // stale name behind.
            if stored_user_name {
                crate::extensions::persist_plugin_enabled(&state_path, &name, false)
                    .map_err(|err| ApiError::internal(err.to_string()))?;
                let snapshot = runtime.snapshot();
                return Ok(Json(json!({ "ok": true, "snapshot": snapshot })));
            }
            let _ = plugin;
            Err(ApiError::bad_request(
                crate::extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON,
            ))
        }
        Some(plugin) => {
            // Older enable handlers stored built-in names in
            // plugins-enabled.json. Clear any stored user name, but only treat
            // it as a stale user-plugin request when a same-named user plugin
            // is still present in the user root; otherwise the built-in itself
            // must still be disabled.
            let stale_user_entry = stored_user_name && user_plugin_entry_present(&root, &name);
            if stored_user_name {
                crate::extensions::persist_plugin_enabled(&state_path, &name, false)
                    .map_err(|err| ApiError::internal(err.to_string()))?;
            }
            if stale_user_entry {
                let snapshot = runtime.snapshot();
                return Ok(Json(json!({ "ok": true, "snapshot": snapshot })));
            }
            persist_plugin_toggle(&root, &name, false, &plugin.scope)
                .map_err(|err| ApiError::internal(err.to_string()))?;
            runtime
                .disable(&name)
                .map_err(|err| ApiError::internal(err.to_string()))?;
            let snapshot = runtime.snapshot();
            Ok(Json(json!({ "ok": true, "snapshot": snapshot })))
        }
        None => {
            // A user plugin whose manifest broke before daemon discovery is
            // not registered in the runtime, but its stored name must still be
            // removable instead of staying stuck in the enabled-state file.
            if stored_user_name {
                crate::extensions::persist_plugin_enabled(&state_path, &name, false)
                    .map_err(|err| ApiError::internal(err.to_string()))?;
                let snapshot = runtime.snapshot();
                return Ok(Json(json!({ "ok": true, "snapshot": snapshot })));
            }
            Err(ApiError::not_found(format!(
                "plugin resource not found: {name}"
            )))
        }
    }
}

async fn reload_plugin(
    State(state): State<Arc<DaemonState>>,
    Path(name): Path<String>,
) -> ApiResult {
    let root_path = {
        let runtime = lock_plugins_read(&state);
        root_path_of(&runtime, &name).ok_or_else(|| ApiError::not_found("unknown plugin"))?
    };
    let manifest = read_validated_manifest(&name, &root_path)?;
    if manifest.name != name {
        return Err(ApiError::bad_request(format!(
            "plugin `{name}` manifest now declares name `{}`; reload cannot rename a plugin",
            manifest.name
        )));
    }

    {
        let mut runtime = lock_plugins_write(&state);
        runtime
            .reload(&name, manifest)
            .map_err(|err| ApiError::internal(err.to_string()))?;
    }
    let runtime = lock_plugins_read(&state);
    Ok(Json(json!({ "ok": true, "snapshot": runtime.snapshot() })))
}

const MAX_PLUGIN_COMMAND_OUTPUT: usize = 1024 * 1024;

async fn read_plugin_stream<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    cap: usize,
) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    let mut exceeded = false;
    let mut buffer = [0u8; 4096];
    loop {
        let read = reader
            .read(&mut buffer)
            .await
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        if output.len().saturating_add(read) > cap {
            exceeded = true;
            continue;
        }
        output.extend_from_slice(&buffer[..read]);
    }
    if exceeded {
        return Err(format!("plugin command output exceeded {cap} bytes"));
    }
    Ok(output)
}

#[cfg(unix)]
async fn stop_plugin_child(child: &mut tokio::process::Child) {
    if let Some(pid) = child.id() {
        let _ = fcode_winjob::kill_process_group(pid);
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}

async fn run_plugin_command(
    definition: fcode_plugin::PluginCommand,
    workspace: PathBuf,
    args: Vec<String>,
) -> Result<String, ApiError> {
    run_plugin_command_bounded(
        definition,
        workspace,
        args,
        MAX_PLUGIN_COMMAND_OUTPUT,
        Duration::from_secs(30),
    )
    .await
    .map_err(ApiError::internal)
}

pub(crate) async fn run_plugin_command_bounded(
    definition: fcode_plugin::PluginCommand,
    workspace: PathBuf,
    args: Vec<String>,
    output_cap: usize,
    timeout: Duration,
) -> Result<String, String> {
    let executable = &definition.executable;
    if executable.is_empty()
        || executable.contains('/')
        || executable.contains('\\')
        || executable == "."
        || executable == ".."
    {
        return Err(format!("invalid bare executable name '{executable}'"));
    }
    let mut command = tokio::process::Command::new(executable);
    command
        .current_dir(&workspace)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    if let Some(home) = std::env::var_os("HOME") {
        command.env("HOME", home);
    }
    command.args(&definition.args).args(&args);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|error| format!("plugin command failed to start: {error}"))?;
    #[cfg(windows)]
    let job = {
        let job = fcode_winjob::JobObject::create()
            .map_err(|error| format!("create Windows job object: {error}"))?;
        if let Some(handle) = child.raw_handle() {
            job.assign(handle)
                .map_err(|error| format!("assign plugin child to job object: {error}"))?;
        }
        Some(job)
    };
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "plugin command stdout unavailable".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "plugin command stderr unavailable".to_string())?;
    let stdout_task = tokio::spawn(read_plugin_stream(stdout, output_cap));
    let stderr_task = tokio::spawn(read_plugin_stream(stderr, output_cap));
    let wait = async {
        #[cfg(windows)]
        let _job = &job;
        let stdout = stdout_task
            .await
            .map_err(|error| format!("plugin stdout task failed: {error}"))?
            .map_err(|error| format!("plugin stdout: {error}"))?;
        let stderr = stderr_task
            .await
            .map_err(|error| format!("plugin stderr task failed: {error}"))?
            .map_err(|error| format!("plugin stderr: {error}"))?;
        let status = child
            .wait()
            .await
            .map_err(|error| format!("plugin command wait failed: {error}"))?;
        Ok::<_, String>((status, stdout, stderr))
    };
    match tokio::time::timeout(timeout, wait).await {
        Ok(Ok((status, stdout, stderr))) => {
            if status.success() {
                Ok(String::from_utf8_lossy(&stdout).into_owned())
            } else {
                Err(format!(
                    "command '{}' failed: {}",
                    definition.name,
                    String::from_utf8_lossy(&stderr)
                ))
            }
        }
        Ok(Err(error)) => {
            #[cfg(unix)]
            stop_plugin_child(&mut child).await;
            Err(error)
        }
        Err(_) => {
            #[cfg(unix)]
            stop_plugin_child(&mut child).await;
            #[cfg(windows)]
            if let Some(job) = &job {
                let _ = job.terminate();
            }
            Err(format!(
                "plugin command timed out after {}s",
                timeout.as_secs()
            ))
        }
    }
}

fn validate_command_workspace(raw_cwd: PathBuf) -> Result<PathBuf, ApiError> {
    let workspace = dunce::canonicalize(&raw_cwd)
        .map_err(|err| ApiError::bad_request(format!("invalid workspace cwd: {err}")))?;
    if !workspace.is_dir() {
        return Err(ApiError::bad_request("workspace cwd is not a directory"));
    }
    let config_root = fcode_provider::config_store::config_dir();
    if let Ok(config_root) = dunce::canonicalize(config_root)
        && workspace.starts_with(config_root)
    {
        return Err(ApiError::bad_request(
            "workspace_not_allowed: plugin commands cannot run inside the fcode config directory",
        ));
    }
    let data_root = crate::schedule::data_dir();
    if let Ok(data_root) = dunce::canonicalize(data_root)
        && workspace.starts_with(data_root)
    {
        return Err(ApiError::bad_request(
            "workspace_not_allowed: plugin commands cannot run inside the fcode data directory",
        ));
    }
    Ok(workspace)
}

#[derive(Debug, Deserialize)]
struct ExecuteBody {
    #[serde(default)]
    command: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    args: Vec<String>,
}

async fn execute_command(
    State(state): State<Arc<DaemonState>>,
    Path(name): Path<String>,
    Json(body): Json<ExecuteBody>,
) -> ApiResult {
    let raw_cwd = body
        .cwd
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let workspace = validate_command_workspace(raw_cwd)?;
    let definition = {
        let runtime = lock_plugins_read(&state);
        let command = if body.command.trim().is_empty() {
            runtime
                .snapshot()
                .plugins
                .into_iter()
                .find(|p| p.name == name)
                .and_then(|p| p.commands.into_iter().next())
                .unwrap_or_else(|| name.clone())
        } else {
            body.command
        };
        runtime
            .declared_command(&name, &command)
            .map_err(|err| ApiError::internal(err.to_string()))?
    };
    let output = run_plugin_command(definition, workspace, body.args).await?;
    Ok(Json(json!({ "ok": true, "output": output })))
}

#[derive(Debug, Deserialize)]
struct DeleteQuery {
    #[serde(default)]
    delete_files: bool,
}

async fn delete_plugin(
    State(state): State<Arc<DaemonState>>,
    Path(name): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> ApiResult {
    let root_path = {
        let runtime = lock_plugins_read(&state);
        root_path_of(&runtime, &name).ok_or_else(|| ApiError::not_found("unknown plugin"))?
    };

    {
        let mut runtime = lock_plugins_write(&state);
        runtime
            .unload(&name)
            .map_err(|err| ApiError::internal(err.to_string()))?;
    }

    // Only remove canonical user-scoped plugin directories, and only on
    // explicit request. Reject symlinked roots and anything outside the
    // canonical plugins root.
    if query.delete_files {
        let canonical_root = dunce::canonicalize(&root_path)
            .map_err(|err| ApiError::bad_request(format!("invalid plugin root: {err}")))?;
        let plugins_canonical =
            dunce::canonicalize(plugins_root()).unwrap_or_else(|_| plugins_root());
        let is_symlink = std::fs::symlink_metadata(&root_path)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(true);
        let is_child =
            canonical_root != plugins_canonical && canonical_root.starts_with(&plugins_canonical);
        if is_symlink || !is_child {
            return Err(ApiError::bad_request(
                "plugin root is not a safe user-scoped plugin directory",
            ));
        }
        std::fs::remove_dir_all(&canonical_root)
            .map_err(|err| ApiError::internal(format!("remove plugin directory: {err}")))?;
    }

    Ok(Json(json!({ "ok": true, "unloaded": name })))
}

async fn list_commands(State(state): State<Arc<DaemonState>>) -> Json<Value> {
    let runtime = lock_plugins_read(&state);
    let commands: Vec<Value> = runtime
        .registered_commands_detailed()
        .into_iter()
        .map(|(plugin, definition)| {
            json!({
                "name": format!("/{}", definition.name.trim_start_matches('/')),
                "plugin": plugin,
                "description": definition.description,
                "args": definition.args,
            })
        })
        .collect();
    Json(json!({ "commands": commands }))
}

#[derive(Debug, Deserialize)]
struct RunCommandBody {
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
}

async fn run_command(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<RunCommandBody>,
) -> ApiResult {
    let raw_cwd = body
        .cwd
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let workspace = validate_command_workspace(raw_cwd)?;
    let (plugin, label, definition) = {
        let runtime = lock_plugins_read(&state);
        let (plugin, found) = runtime
            .find_command(&body.command)
            .ok_or_else(|| ApiError::not_found(format!("unknown command `{}`", body.command)))?;
        let definition = runtime
            .declared_command(&plugin, &found.name)
            .map_err(|err| ApiError::internal(err.to_string()))?;
        (
            plugin,
            format!("/{}", found.name.trim_start_matches('/')),
            definition,
        )
    };
    let output = run_plugin_command(definition, workspace, body.args).await?;
    Ok(Json(json!({
        "ok": true,
        "command": label,
        "plugin": plugin,
        "output": output,
    })))
}

/// Build the plugin management router.
pub fn router() -> Router<Arc<DaemonState>> {
    router_with_root(plugins_root())
}

/// Testable variant that lets callers scope where new plugins are scaffolded.
fn router_with_root(root: PathBuf) -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/plugins", get(list_plugins))
        .route("/api/v1/commands", get(list_commands))
        .route("/api/v1/commands/run", post(run_command))
        .route("/api/v1/plugins/create", post(create_plugin))
        .route("/api/v1/plugins/{name}/enable", post(enable_plugin))
        .route("/api/v1/plugins/{name}/disable", post(disable_plugin))
        .route("/api/v1/plugins/{name}/reload", post(reload_plugin))
        .route("/api/v1/plugins/{name}/execute", post(execute_command))
        .route("/api/v1/plugins/{name}", delete(delete_plugin))
        .layer(Extension(root))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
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

    fn test_state(dir: &FsPath) -> Arc<DaemonState> {
        let engine = fcode_core::SessionEngine::open(
            dir.join("plugins-test.sqlite3"),
            Arc::new(DummyBackend),
        )
        .expect("open test engine");
        Arc::new(DaemonState::new(engine))
    }

    async fn json_response(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn get_plugins_returns_full_overview() {
        let tmp = tempfile::tempdir().unwrap();
        let app = router().with_state(test_state(tmp.path()));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/plugins")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK);
        for key in [
            "snapshot",
            "commands",
            "tools",
            "triggers",
            "mcp_bridges",
            "ui_schemas",
            "services",
        ] {
            assert!(body.get(key).is_some(), "missing key: {key}");
        }
        assert!(body["snapshot"]["plugins"].as_array().is_some());
    }

    #[tokio::test]
    async fn bundle_manifest_registers_slash_commands_tools_and_mcp_declarations() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = r#"
name = "bundle-math"
version = "0.1.0"
description = "Generic extension bundle"
capabilities = ["commands.register", "tools.register", "mcp.bridge", "process"]

[[commands]]
name = "/math"
description = "Evaluate math"
executable = "echo"
args = ["math"]

[[commands]]
name = "prove"
description = "Prove theorem"
executable = "echo"
args = ["prove"]

[[commands]]
name = "hack"
description = "Security workflow"
executable = "echo"
args = ["hack"]

[[commands]]
name = "bounty"
description = "Bounty workflow"
executable = "echo"
args = ["bounty"]

[[tools]]
name = "math_solve"
description = "Solve expression"
parameters = { type = "object", properties = {} }
executable = "echo"

[[mcp_bridges]]
name = "bundle-mcp"
command = "echo"
"#;
        let parsed = fcode_plugin::parse_manifest(manifest).expect("manifest");
        let mut runtime = fcode_plugin::CordisRuntime::new();
        runtime.register(parsed, tmp.path().to_path_buf(), "user", true);
        runtime.start_all().expect("start");
        let state = Arc::new(
            DaemonState::new(test_state(tmp.path()).engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(tmp.path().to_path_buf()).with_state(Arc::clone(&state));
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/commands")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK);
        let names: Vec<&str> = body["commands"]
            .as_array()
            .expect("commands")
            .iter()
            .filter_map(|command| command["name"].as_str())
            .collect();
        for wanted in ["/math", "/prove", "/hack", "/bounty"] {
            assert!(names.contains(&wanted), "missing {wanted}: {names:?}");
        }
        let plugins = router_with_root(tmp.path().to_path_buf()).with_state(Arc::clone(&state));
        let response = plugins
            .oneshot(
                Request::builder()
                    .uri("/api/v1/plugins")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (_, overview) = json_response(response).await;
        assert_eq!(overview["tools"][0]["name"], json!("math_solve"));
        assert_eq!(overview["mcp_bridges"][0]["name"], json!("bundle-mcp"));

        let cwd = tmp.path().to_path_buf();
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/commands/run")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"command": "/math", "args": ["2+2"], "cwd": cwd}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, output) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "output: {output}");
        assert_eq!(output["ok"], json!(true));
        assert!(
            output["output"]
                .as_str()
                .unwrap_or_default()
                .contains("2+2")
        );
    }

    #[tokio::test]
    async fn create_then_enable_disable_lifecycle() {
        let tmp = tempfile::tempdir().unwrap();
        let plugins_root = tmp.path().join("plugins");
        std::fs::create_dir_all(&plugins_root).expect("mkdir");
        let app = router_with_root(plugins_root).with_state(test_state(tmp.path()));

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/create")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"name":"demo","template":"statusline"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(body["ok"], json!(true));
        assert!(body.get("path").is_some());
        assert!(tmp.path().join("plugins").join("demo").exists());

        for action in ["enable", "disable"] {
            let uri = format!("/api/v1/plugins/demo/{action}");
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, body) = json_response(response).await;
            assert_eq!(status, StatusCode::OK, "body: {body}");
            assert_eq!(body["ok"], json!(true));
            assert!(body.get("snapshot").is_some());
            // Every toggle persists to the one enabled-state file the CLI reads.
            let persisted =
                std::fs::read_to_string(tmp.path().join("plugins-enabled.json")).expect("state");
            let value: Value = serde_json::from_str(&persisted).expect("state json");
            let names: Vec<&str> = value["enabled"]
                .as_array()
                .expect("enabled list")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert_eq!(
                names.contains(&"demo"),
                action == "enable",
                "state after {action}: {persisted}"
            );
        }

        // The scaffolded manifest must remain on disk after the lifecycle.
        assert!(
            tmp.path()
                .join("plugins")
                .join("demo")
                .join("fcode-plugin.toml")
                .is_file()
        );
    }

    #[tokio::test]
    async fn failed_persistence_leaves_the_runtime_unchanged() {
        let tmp = tempfile::tempdir().unwrap();
        let plugins_root = tmp.path().join("plugins");
        std::fs::create_dir_all(&plugins_root).expect("mkdir");
        let state_path = tmp.path().join("plugins-enabled.json");
        // A directory at the state-file path makes every save fail.
        std::fs::create_dir_all(&state_path).expect("state path directory");
        let engine = test_state(tmp.path());
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone()).with_plugins(Arc::new(
                std::sync::RwLock::new(discover_and_load_runtime_in(&plugins_root, &state_path)),
            )),
        );
        let app = router_with_root(plugins_root.clone()).with_state(Arc::clone(&state));

        // Creation must fail before registering the scaffolded plugin.
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/create")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"name":"demo","template":"statusline"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
        assert!(
            snapshot_plugin(&state.plugins.read().unwrap(), "demo").is_none(),
            "a failed save must not register the created plugin"
        );

        // Enablement of an installed disabled plugin must fail before
        // changing the runtime.
        std::fs::write(
            plugins_root.join("demo").join("fcode-plugin.toml"),
            trust_manifest("installed", "1.0.0"),
        )
        .expect("rewrite manifest");
        let runtime = discover_and_load_runtime_in(&plugins_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(plugins_root).with_state(Arc::clone(&state));
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/installed/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
        assert!(
            !snapshot_plugin(&state.plugins.read().unwrap(), "installed")
                .expect("plugin registered")
                .enabled,
            "a failed save must leave the plugin disabled in the runtime"
        );
    }

    #[tokio::test]
    async fn v2_plugin_reports_the_same_state_to_the_cli_and_the_api() {
        // Issue 111 acceptance: one v2 plugin declaring `ui.panels` and
        // `vertical.mode` must give the same answer from the CLI discovery
        // path and from `GET /api/v1/plugins`, including the enabled state
        // from the single shared state file.
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        std::fs::create_dir_all(user_root.join("freverse")).expect("mkdir");
        std::fs::write(
            user_root.join("freverse").join("fcode-plugin.toml"),
            r##"
name = "freverse"
version = "1.0.0"
description = "Reverse engineering vertical"
capabilities = ["commands.register", "process", "ui.panels", "vertical.mode"]

[[commands]]
name = "status_json"
description = "Return status"
executable = "echo"
args = ["{}"]

[vertical]
id = "freverse"
display_name = "Freverse"
accent_hex = "#E5484D"
default_mode = "focus"

[[modes]]
id = "focus"
slash_command = "/freverse"
label = "Freverse"

[[ui_panels]]
id = "status"
title = "Status"
slot = "inspector"
kind = "status_ledger"
source_command = "status_json"
"##,
        )
        .expect("write manifest");
        let state_path = tmp.path().join("plugins-enabled.json");
        let workspace = tmp.path().join("workspace");
        let engine = fcode_core::SessionEngine::open(
            tmp.path().join("v2-parity.sqlite3"),
            Arc::new(DummyBackend),
        )
        .expect("open test engine");

        type View = (String, String, bool, Vec<String>);
        let cli_view = || -> View {
            let discovery =
                crate::extensions::discover_plugins_in(&workspace, &user_root, &state_path);
            assert!(discovery.broken.is_empty(), "{:?}", discovery.broken);
            discovery
                .plugins
                .iter()
                .find(|plugin| plugin.manifest.name == "freverse")
                .map(|plugin| {
                    (
                        plugin.manifest.name.clone(),
                        plugin.scope.clone(),
                        plugin.enabled,
                        plugin.manifest.capabilities.clone(),
                    )
                })
                .expect("the CLI must discover the v2 plugin")
        };
        let api_view = || async {
            let runtime = discover_and_load_runtime_in(&user_root, &state_path);
            let state = Arc::new(
                DaemonState::new(engine.clone())
                    .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
            );
            let app = router_with_root(user_root.clone()).with_state(state);
            let response = app
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/plugins")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, body) = json_response(response).await;
            assert_eq!(status, StatusCode::OK);
            body["snapshot"]["plugins"]
                .as_array()
                .expect("plugins")
                .iter()
                .find(|plugin| plugin["name"] == json!("freverse"))
                .map(|plugin| {
                    (
                        plugin["name"].as_str().unwrap_or_default().to_string(),
                        plugin["scope"].as_str().unwrap_or_default().to_string(),
                        plugin["enabled"].as_bool().unwrap_or(false),
                        plugin["capabilities"]
                            .as_array()
                            .expect("capabilities")
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect(),
                    )
                })
                .expect("the API must show the v2 plugin")
        };

        // Discovered but not enabled: both views say `off`.
        assert_eq!(cli_view(), api_view().await);
        assert!(!cli_view().2);

        // Enabled from the CLI: both views say `on`.
        crate::extensions::set_plugin_enabled_in(
            &workspace,
            &user_root,
            &state_path,
            "freverse",
            true,
        )
        .expect("enable");
        assert!(cli_view().2);
        assert_eq!(cli_view(), api_view().await);

        // Disabled through the API: persisted to the same file, and the CLI
        // sees the change.
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(state);
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/freverse/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert!(!cli_view().2, "the API disable must reach the shared file");
        assert_eq!(cli_view(), api_view().await);
    }

    /// A valid trust-fixture manifest named `name`.
    fn trust_manifest(name: &str, version: &str) -> String {
        format!(
            "name = \"{name}\"\nversion = \"{version}\"\ndescription = \"Trust fixture\"\ncapabilities = [\"commands.register\"]\n\n[[commands]]\nname = \"hello\"\ndescription = \"Hello\"\nexecutable = \"echo\"\n"
        )
    }

    fn snapshot_plugin(
        runtime: &fcode_plugin::CordisRuntime,
        name: &str,
    ) -> Option<fcode_plugin::PluginRecordView> {
        runtime
            .snapshot()
            .plugins
            .into_iter()
            .find(|plugin| plugin.name == name)
    }

    async fn plugins_overview(state: Arc<DaemonState>, root: PathBuf) -> (StatusCode, Value) {
        let app = router_with_root(root).with_state(state);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/plugins")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        json_response(response).await
    }

    #[tokio::test]
    async fn workspace_plugin_daemon_routes_refuse_with_the_listing_reason() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        std::fs::create_dir_all(&user_root).expect("mkdir");
        let manifest =
            fcode_plugin::parse_manifest(&trust_manifest("repo-only", "1.0.0")).expect("manifest");
        let mut runtime = fcode_plugin::CordisRuntime::new();
        runtime.register(
            manifest,
            tmp.path()
                .join("repo")
                .join(".fcode")
                .join("plugins")
                .join("repo-only"),
            "workspace",
            false,
        );
        let state = Arc::new(
            DaemonState::new(test_state(tmp.path()).engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root).with_state(state);
        let state_path = tmp.path().join("plugins-enabled.json");

        for action in ["enable", "disable"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/v1/plugins/repo-only/{action}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, body) = json_response(response).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
            assert_eq!(
                body["error"],
                json!(crate::extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON)
            );
            assert!(
                !state_path.exists(),
                "a refused workspace route must not write state"
            );
        }
    }

    #[tokio::test]
    async fn list_shows_how_to_enable_an_installed_off_plugin() {
        // An installed user plugin stays off until enabled; the list must say
        // how to enable it.
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        std::fs::create_dir_all(user_root.join("quiet")).expect("mkdir");
        std::fs::write(
            user_root.join("quiet").join("fcode-plugin.toml"),
            trust_manifest("quiet", "1.0.0"),
        )
        .expect("write manifest");
        let state_path = tmp.path().join("plugins-enabled.json");
        let engine = fcode_core::SessionEngine::open(
            tmp.path().join("enable-hint.sqlite3"),
            Arc::new(DummyBackend),
        )
        .expect("open test engine");

        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let (status, body) = plugins_overview(state, user_root.clone()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["how_to_enable"]["plugins"], json!(["quiet"]));
        assert!(
            body["how_to_enable"]["hint"]
                .as_str()
                .is_some_and(|hint| hint.contains("fcode plugins enable quiet")
                    || hint.contains("fcode plugins enable <name>")),
            "hint must name the command: {}",
            body["how_to_enable"]
        );

        // After enabling, a fresh load starts it and the hint is gone.
        crate::extensions::set_plugin_enabled_in(
            &tmp.path().join("empty-workspace"),
            &user_root,
            &state_path,
            "quiet",
            true,
        )
        .expect("enable");
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "quiet")
                .expect("registered")
                .enabled
        );
        let state = Arc::new(
            DaemonState::new(engine).with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let (status, body) = plugins_overview(state, user_root.clone()).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.get("how_to_enable").is_none(),
            "no hint once everything is enabled: {body}"
        );
    }

    #[tokio::test]
    async fn enable_rejects_broken_manifest_with_the_cli_message_and_disable_ignores_it() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        std::fs::create_dir_all(user_root.join("blocked")).unwrap();
        std::fs::create_dir_all(user_root.join("running")).unwrap();
        std::fs::write(
            user_root.join("blocked").join("fcode-plugin.toml"),
            trust_manifest("blocked", "1.0.0"),
        )
        .unwrap();
        std::fs::write(
            user_root.join("running").join("fcode-plugin.toml"),
            trust_manifest("running", "1.0.0"),
        )
        .unwrap();
        std::fs::write(&state_path, r#"{"enabled":["running"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        // Break both manifests after daemon discovery.
        for name in ["blocked", "running"] {
            std::fs::write(
                user_root.join(name).join("fcode-plugin.toml"),
                "not = [valid",
            )
            .unwrap();
        }

        let cli_error = crate::extensions::set_plugin_enabled_in(
            &tmp.path().join("empty-workspace"),
            &user_root,
            &state_path,
            "blocked",
            true,
        )
        .expect_err("the CLI refuses a broken manifest");
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/blocked/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert_eq!(body["error"], json!(cli_error));
        assert_eq!(
            std::fs::read_to_string(&state_path).unwrap(),
            r#"{"enabled":["running"]}"#,
            "the broken enable must not touch the enabled-state file"
        );
        assert!(
            !snapshot_plugin(&state.plugins.read().unwrap(), "blocked")
                .expect("blocked registered")
                .enabled
        );

        // Disable needs no valid manifest.
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/running/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(
            crate::extensions::load_plugin_state_from(&state_path),
            Vec::<String>::new()
        );
        assert!(
            !snapshot_plugin(&state.plugins.read().unwrap(), "running")
                .expect("running registered")
                .enabled
        );
    }

    #[tokio::test]
    async fn reload_keeps_plugins_that_are_off_in_the_state_file_off() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        std::fs::create_dir_all(user_root.join("quiet")).unwrap();
        std::fs::write(
            user_root.join("quiet").join("fcode-plugin.toml"),
            trust_manifest("quiet", "1.0.0"),
        )
        .unwrap();
        std::fs::create_dir_all(user_root.join("loud")).unwrap();
        std::fs::write(
            user_root.join("loud").join("fcode-plugin.toml"),
            trust_manifest("loud", "1.0.0"),
        )
        .unwrap();
        std::fs::write(&state_path, r#"{"enabled":["loud"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        std::fs::write(
            user_root.join("quiet").join("fcode-plugin.toml"),
            trust_manifest("quiet", "1.0.1"),
        )
        .unwrap();
        std::fs::write(
            user_root.join("loud").join("fcode-plugin.toml"),
            trust_manifest("loud", "1.0.1"),
        )
        .unwrap();

        for name in ["quiet", "loud"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/v1/plugins/{name}/reload"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, body) = json_response(response).await;
            assert_eq!(status, StatusCode::OK, "reload {name}: {body}");
        }

        let runtime = state.plugins.read().unwrap();
        let quiet = snapshot_plugin(&runtime, "quiet").expect("quiet registered");
        assert!(!quiet.enabled, "a plugin off in the state file stays off");
        assert_eq!(quiet.version, "1.0.1");
        assert_eq!(
            quiet.lifecycle,
            fcode_plugin::PluginLifecycleState::Disposed
        );
        let loud = snapshot_plugin(&runtime, "loud").expect("loud registered");
        assert!(loud.enabled);
        assert_eq!(loud.version, "1.0.1");
        assert_eq!(loud.lifecycle, fcode_plugin::PluginLifecycleState::Ready);
        drop(runtime);

        let discovery = crate::extensions::discover_plugins_in(
            &tmp.path().join("empty-workspace"),
            &user_root,
            &state_path,
        );
        let quiet = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "quiet")
            .expect("quiet discovered");
        assert!(
            !quiet.enabled,
            "the state file and discovery still report the plugin off"
        );
        assert_eq!(
            crate::extensions::load_plugin_state_from(&state_path),
            vec!["loud".to_string()]
        );
    }

    #[tokio::test]
    async fn rejected_enable_restores_state_and_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        std::fs::create_dir_all(user_root.join("alpha")).unwrap();
        std::fs::write(
            user_root.join("alpha").join("fcode-plugin.toml"),
            "name = \"alpha\"\nversion = \"1.0.0\"\ndescription = \"Cycle\"\ninject = [\"svc_b\"]\nprovide = [\"svc_a\"]\n",
        )
        .unwrap();
        std::fs::create_dir_all(user_root.join("beta")).unwrap();
        std::fs::write(
            user_root.join("beta").join("fcode-plugin.toml"),
            "name = \"beta\"\nversion = \"1.0.0\"\ndescription = \"Cycle\"\ninject = [\"svc_a\"]\nprovide = [\"svc_b\"]\n",
        )
        .unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "enable alpha: {body}");
        let state_before = std::fs::read_to_string(&state_path).expect("state after alpha");
        let alpha_before =
            snapshot_plugin(&state.plugins.read().unwrap(), "alpha").expect("alpha registered");
        assert!(alpha_before.enabled);
        assert_eq!(
            alpha_before.lifecycle,
            fcode_plugin::PluginLifecycleState::PendingDeps(vec!["svc_b".to_string()])
        );

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/beta/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("cyclic")),
            "body: {body}"
        );

        assert_eq!(
            std::fs::read_to_string(&state_path).expect("state after rejected beta"),
            state_before,
            "a rejected enable must restore the enabled-state file"
        );
        let runtime = state.plugins.read().unwrap();
        let alpha_after = snapshot_plugin(&runtime, "alpha").expect("alpha registered");
        assert!(alpha_after.enabled);
        assert_eq!(alpha_after.lifecycle, alpha_before.lifecycle);
        let beta_after = snapshot_plugin(&runtime, "beta").expect("beta registered");
        assert!(!beta_after.enabled, "beta stays disabled after rejection");
        assert_eq!(
            beta_after.lifecycle,
            fcode_plugin::PluginLifecycleState::Disposed
        );
        assert!(!runtime.service_registry().has("svc_a"));
        assert!(!runtime.service_registry().has("svc_b"));
    }

    #[tokio::test]
    async fn reload_rejects_a_manifest_that_fails_file_validation() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugin_dir = user_root.join("prompter");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        let manifest = |version: &str| {
            format!(
                "name = \"prompter\"\nversion = \"{version}\"\ndescription = \"Prompt parity\"\ncapabilities = [\"vertical.mode\"]\n\n[vertical]\nid = \"prompter\"\ndisplay_name = \"Prompter\"\naccent_hex = \"#E5484D\"\nsystem_prompt_file = \"prompt.md\"\n\n[[modes]]\nid = \"focus\"\nslash_command = \"/prompter\"\nlabel = \"Prompter\"\n"
            )
        };
        std::fs::write(plugin_dir.join("fcode-plugin.toml"), manifest("1.0.0")).unwrap();
        std::fs::write(plugin_dir.join("prompt.md"), "You are Prompter.\n").unwrap();
        std::fs::write(&state_path, r#"{"enabled":["prompter"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        std::fs::write(plugin_dir.join("fcode-plugin.toml"), manifest("1.0.1")).unwrap();
        std::fs::remove_file(plugin_dir.join("prompt.md")).unwrap();
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/prompter/reload")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("invalid manifest")),
            "body: {body}"
        );
        let runtime = state.plugins.read().unwrap();
        let prompter = snapshot_plugin(&runtime, "prompter").expect("prompter registered");
        assert_eq!(
            prompter.version, "1.0.0",
            "the failed reload must not apply"
        );
        assert!(prompter.enabled);
    }

    #[tokio::test]
    async fn builtin_toggle_uses_plugins_json_and_never_leaks_into_user_state() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        std::fs::create_dir_all(&user_root).unwrap();
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugins_json = tmp.path().join("plugins.json");
        std::fs::write(&state_path, r#"{"enabled":["kept"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "custom-statusline-plugin")
                .expect("bundled plugin discovered")
                .enabled
        );
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        for (action, expected) in [("disable", false), ("enable", true), ("disable", false)] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/v1/plugins/custom-statusline-plugin/{action}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, body) = json_response(response).await;
            assert_eq!(status, StatusCode::OK, "{action}: {body}");
            assert_eq!(
                snapshot_plugin(&state.plugins.read().unwrap(), "custom-statusline-plugin")
                    .expect("builtin registered")
                    .enabled,
                expected
            );
            assert_eq!(
                crate::extensions::load_plugin_state_from(&state_path),
                vec!["kept".to_string()],
                "built-in toggles must not touch the user enabled-state file"
            );
            let value: Value = serde_json::from_str(
                &std::fs::read_to_string(&plugins_json).expect("plugins.json"),
            )
            .expect("plugins.json json");
            assert_eq!(
                value["plugins"]["custom-statusline-plugin"],
                json!(expected)
            );
        }

        let fresh = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            !snapshot_plugin(&fresh, "custom-statusline-plugin")
                .expect("bundled plugin discovered")
                .enabled,
            "a disabled built-in stays off on the next start"
        );

        let shadow_dir = user_root.join("custom-statusline-plugin");
        std::fs::create_dir_all(&shadow_dir).unwrap();
        std::fs::write(
            shadow_dir.join("fcode-plugin.toml"),
            trust_manifest("custom-statusline-plugin", "1.0.0"),
        )
        .unwrap();
        let shadow = discover_and_load_runtime_in(&user_root, &state_path);
        let user_plugin = snapshot_plugin(&shadow, "custom-statusline-plugin")
            .expect("same-name user plugin discovered");
        assert_eq!(user_plugin.scope, "user");
        assert!(
            !user_plugin.enabled,
            "turning a built-in off must not enable a same-name user plugin later"
        );
    }

    #[tokio::test]
    async fn disable_of_legacy_builtin_stored_name_also_disables_the_builtin() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        std::fs::create_dir_all(&user_root).unwrap();
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugins_json = tmp.path().join("plugins.json");
        std::fs::write(&state_path, r#"{"enabled":["custom-statusline-plugin"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "custom-statusline-plugin")
                .expect("bundled plugin discovered")
                .enabled
        );
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root).with_state(Arc::clone(&state));

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/custom-statusline-plugin/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(body["ok"], json!(true));
        assert!(
            crate::extensions::load_plugin_state_from(&state_path).is_empty(),
            "the legacy stored name must be cleared"
        );
        assert!(
            !snapshot_plugin(&state.plugins.read().unwrap(), "custom-statusline-plugin")
                .expect("builtin registered")
                .enabled,
            "the built-in must still be disabled in the runtime"
        );
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&plugins_json).expect("plugins.json"))
                .expect("plugins.json json");
        assert_eq!(
            value["plugins"]["custom-statusline-plugin"],
            json!(false),
            "the built-in disable must be persisted in plugins.json"
        );
    }

    #[tokio::test]
    async fn disable_of_stale_user_entry_does_not_toggle_same_named_builtin() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let shadow_dir = user_root.join("custom-statusline-plugin");
        std::fs::create_dir_all(&shadow_dir).unwrap();
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugins_json = tmp.path().join("plugins.json");
        std::fs::write(&state_path, r#"{"enabled":["custom-statusline-plugin"]}"#).unwrap();
        std::fs::write(shadow_dir.join("fcode-plugin.toml"), "not = [valid").unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "custom-statusline-plugin")
                .expect("bundled fallback discovered")
                .enabled
        );
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root).with_state(Arc::clone(&state));

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/custom-statusline-plugin/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert!(
            crate::extensions::load_plugin_state_from(&state_path).is_empty(),
            "the stale user name must be cleared"
        );
        assert!(
            snapshot_plugin(&state.plugins.read().unwrap(), "custom-statusline-plugin")
                .expect("builtin registered")
                .enabled,
            "clearing a stale user entry must not disable the same-named built-in"
        );
        assert!(
            !plugins_json.exists(),
            "clearing a stale user entry must not write built-in state"
        );
    }

    #[tokio::test]
    async fn disable_of_stale_user_entry_in_repo_named_dir_does_not_toggle_builtin() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let shadow_dir = user_root.join("statusline-pack");
        std::fs::create_dir_all(&shadow_dir).unwrap();
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugins_json = tmp.path().join("plugins.json");
        std::fs::write(&state_path, r#"{"enabled":["custom-statusline-plugin"]}"#).unwrap();
        std::fs::write(
            shadow_dir.join("fcode-plugin.toml"),
            "name = \"custom-statusline-plugin\"\nversion = \"1.0.0\"\ndescription = \"Broken user plugin\"\ncapabilities = [\"unknown.capability\"]\n",
        )
        .unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "custom-statusline-plugin")
                .expect("bundled fallback discovered")
                .enabled
        );
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root).with_state(Arc::clone(&state));

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/custom-statusline-plugin/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert!(
            crate::extensions::load_plugin_state_from(&state_path).is_empty(),
            "the stale user name must be cleared"
        );
        assert!(
            snapshot_plugin(&state.plugins.read().unwrap(), "custom-statusline-plugin")
                .expect("builtin registered")
                .enabled,
            "clearing a stale user entry must not disable the same-named built-in"
        );
        assert!(
            !plugins_json.exists(),
            "clearing a stale user entry must not write built-in state"
        );
    }

    #[tokio::test]
    async fn disable_clears_a_stored_name_whose_manifest_broke_before_startup() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugin_dir = user_root.join("broken");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("fcode-plugin.toml"),
            trust_manifest("broken", "1.0.0"),
        )
        .unwrap();
        std::fs::write(&state_path, r#"{"enabled":["broken"]}"#).unwrap();
        std::fs::write(plugin_dir.join("fcode-plugin.toml"), "not = [valid").unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "broken").is_none(),
            "the broken manifest is not registered in the runtime"
        );
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root).with_state(state);

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/broken/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(body["ok"], json!(true));
        assert!(crate::extensions::load_plugin_state_from(&state_path).is_empty());

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/missing/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");
    }

    #[tokio::test]
    async fn enable_asks_for_a_reload_when_the_manifest_content_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugin_dir = user_root.join("alpha");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("fcode-plugin.toml"),
            trust_manifest("alpha", "1.0.0"),
        )
        .unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        std::fs::write(
            plugin_dir.join("fcode-plugin.toml"),
            trust_manifest("alpha", "1.0.1"),
        )
        .unwrap();
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("reload")),
            "body: {body}"
        );
        assert!(crate::extensions::load_plugin_state_from(&state_path).is_empty());
        assert_eq!(
            snapshot_plugin(&state.plugins.read().unwrap(), "alpha")
                .expect("alpha registered")
                .version,
            "1.0.0"
        );

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/reload")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "reload: {body}");

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "enable after reload: {body}");
        let alpha =
            snapshot_plugin(&state.plugins.read().unwrap(), "alpha").expect("alpha registered");
        assert!(alpha.enabled);
        assert_eq!(alpha.version, "1.0.1");
        assert_eq!(
            crate::extensions::load_plugin_state_from(&state_path),
            vec!["alpha".to_string()]
        );
    }

    #[tokio::test]
    async fn enable_refuses_a_manifest_whose_name_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugin_dir = user_root.join("alpha");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("fcode-plugin.toml"),
            trust_manifest("alpha", "1.0.0"),
        )
        .unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        std::fs::write(
            plugin_dir.join("fcode-plugin.toml"),
            trust_manifest("renamed", "1.0.0"),
        )
        .unwrap();
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("declares name `renamed`")),
            "body: {body}"
        );
        assert!(crate::extensions::load_plugin_state_from(&state_path).is_empty());
        assert!(
            !snapshot_plugin(&state.plugins.read().unwrap(), "alpha")
                .expect("alpha registered")
                .enabled
        );

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/reload")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("declares name `renamed`")),
            "body: {body}"
        );
    }

    #[tokio::test]
    async fn reload_rejects_a_dependency_cycle_before_changing_runtime_state() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        let cycle_manifest = |name: &str, inject: &str, provide: &str| {
            format!(
                "name = \"{name}\"\nversion = \"1.0.0\"\ndescription = \"Cycle\"\ninject = [\"{inject}\"]\nprovide = [\"{provide}\"]\n"
            )
        };
        let alpha_dir = user_root.join("alpha");
        let beta_dir = user_root.join("beta");
        std::fs::create_dir_all(&alpha_dir).unwrap();
        std::fs::create_dir_all(&beta_dir).unwrap();
        std::fs::write(
            alpha_dir.join("fcode-plugin.toml"),
            cycle_manifest("alpha", "svc_b", "svc_a"),
        )
        .unwrap();
        std::fs::write(
            beta_dir.join("fcode-plugin.toml"),
            "name = \"beta\"\nversion = \"1.0.0\"\ndescription = \"Cycle\"\nprovide = [\"svc_b\"]\n",
        )
        .unwrap();
        std::fs::write(&state_path, r#"{"enabled":["alpha","beta"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let baseline_ready_count = {
            let snapshot = runtime.snapshot();
            let ready_user_plugins = snapshot
                .plugins
                .iter()
                .filter(|plugin| plugin.scope == "user")
                .collect::<Vec<_>>();
            assert_eq!(ready_user_plugins.len(), 2, "{:?}", snapshot.plugins);
            assert!(
                ready_user_plugins
                    .iter()
                    .all(|plugin| plugin.lifecycle == fcode_plugin::PluginLifecycleState::Ready),
                "{:?}",
                snapshot.plugins
            );
            assert!(runtime.service_registry().has("svc_a"));
            assert!(runtime.service_registry().has("svc_b"));
            snapshot.ready_count
        };
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        std::fs::write(
            beta_dir.join("fcode-plugin.toml"),
            cycle_manifest("beta", "svc_a", "svc_b"),
        )
        .unwrap();
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/beta/reload")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("cyclic")),
            "body: {body}"
        );
        let runtime = state.plugins.read().unwrap();
        let beta = snapshot_plugin(&runtime, "beta").expect("beta registered");
        assert_eq!(beta.lifecycle, fcode_plugin::PluginLifecycleState::Ready);
        assert!(runtime.service_registry().has("svc_a"));
        assert!(
            runtime.service_registry().has("svc_b"),
            "a rejected reload must not withdraw services before cycle validation"
        );
        assert_eq!(runtime.snapshot().ready_count, baseline_ready_count);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn plugin_timeout_stops_grandchild_that_keeps_stdout_open() {
        let tmp = tempfile::tempdir().unwrap();
        let pid_path = tmp.path().join("grandchild.pid");
        let heartbeat_path = tmp.path().join("heartbeat");
        let script = r#"(i=0; while [ "$i" -lt 80 ]; do printf 'tick\n' >> "$2"; i=$((i + 1)); sleep 0.05; done) &
printf '%s\n' "$!" > "$1"
exit 0"#;
        let command = fcode_plugin::PluginCommand {
            name: "grandchild-timeout".to_string(),
            description: String::new(),
            executable: "sh".to_string(),
            args: vec!["-c".to_string(), script.to_string(), "sh".to_string()],
        };
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            run_plugin_command_bounded(
                command,
                tmp.path().to_path_buf(),
                vec![
                    pid_path.to_string_lossy().into_owned(),
                    heartbeat_path.to_string_lossy().into_owned(),
                ],
                64 * 1024,
                Duration::from_secs(1),
            ),
        )
        .await
        .expect("plugin command must return within the outer bound");
        assert_eq!(
            result.expect_err("plugin command should time out"),
            "plugin command timed out after 1s"
        );

        let pid_text = std::fs::read_to_string(&pid_path).expect("grandchild pid file");
        let grandchild_pid: u32 = pid_text.trim().parse().expect("grandchild pid");
        assert!(grandchild_pid > 1);
        let first_len = std::fs::metadata(&heartbeat_path)
            .expect("heartbeat file")
            .len();
        assert!(first_len > 0, "grandchild never started");
        tokio::time::sleep(Duration::from_millis(150)).await;
        let settled_len = std::fs::metadata(&heartbeat_path)
            .expect("heartbeat file")
            .len();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let after_len = std::fs::metadata(&heartbeat_path)
            .expect("heartbeat file")
            .len();
        assert_eq!(
            settled_len, after_len,
            "grandchild pid {grandchild_pid} is still running after timeout"
        );
    }
}
