// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use super::*;
use ext as extensions;

pub(super) fn cmd_skills(mut args: Vec<String>) -> Result<(), String> {
    let command = args.first().cloned().unwrap_or_else(|| "list".to_string());
    if !args.is_empty() {
        args.remove(0);
    }
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    match command.as_str() {
        "list" => {
            let json = args.iter().any(|arg| arg == "--json");
            let skills = extensions::discover_skills(&cwd);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({"skills": skills}))
                        .map_err(|error| error.to_string())?
                );
            } else if skills.is_empty() {
                println!("no skills found · add .fcode/skills/<name>/SKILL.md");
            } else {
                for skill in skills {
                    println!(
                        "{}  {:<9}  {}\n  {}",
                        skill.name, skill.scope, skill.description, skill.path
                    );
                }
            }
        }
        "install" => {
            let url = args
                .first()
                .filter(|arg| !arg.starts_with("--"))
                .cloned()
                .ok_or("skills install requires an https Git URL")?;
            let mut pin = None;
            let mut version = None;
            let mut sha256 = None;
            let mut workspace = false;
            let mut iter = args.into_iter().skip(1);
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--pin" => pin = Some(iter.next().ok_or("--pin requires a commit SHA")?),
                    "--version" => {
                        version = Some(iter.next().ok_or("--version requires a semver")?)
                    }
                    "--sha256" => {
                        sha256 = Some(iter.next().ok_or("--sha256 requires a hex digest")?)
                    }
                    "--workspace" => workspace = true,
                    other => return Err(format!("unknown skills install option `{other}`")),
                }
            }
            let pin = pin.ok_or("skills install requires --pin <40-char SHA>")?;
            let path = extensions::install_skill_verified(
                &url,
                &pin,
                workspace.then_some(cwd.as_path()),
                version.as_deref(),
                sha256.as_deref(),
            )?;
            println!("installed {} at {}", pin, path.display());
        }
        "paths" => {
            for root in extensions::skill_roots(&cwd) {
                println!("{:<9} {}", root.scope, root.path);
            }
        }
        other => return Err(format!("unknown skills command `{other}`")),
    }
    Ok(())
}

/// Render the `fcode plugins list` output for one discovery run: every valid
/// plugin, every broken manifest, the reason a workspace plugin cannot run,
/// and, when a user plugin is installed but off, the command that starts it.
#[cfg(test)]
fn plugin_list_lines(discovery: &extensions::PluginDiscovery) -> Vec<String> {
    plugin_list_lines_with_pending(discovery, &BTreeMap::new())
}

/// Capture the file-derived enabled state of user plugins before the running
/// daemon's state replaces it, so a pending restart can be reported.
fn configured_user_plugin_state(discovery: &extensions::PluginDiscovery) -> BTreeMap<String, bool> {
    discovery
        .plugins
        .iter()
        .filter(|plugin| plugin.scope == "user")
        .map(|plugin| (plugin.manifest.name.clone(), plugin.enabled))
        .collect()
}

/// Names of user plugins whose shared enabled-state file differs from the
/// live daemon state, mapped to the configured state waiting for a restart.
fn pending_plugin_changes(
    discovery: &extensions::PluginDiscovery,
    configured: &BTreeMap<String, bool>,
) -> BTreeMap<String, bool> {
    discovery
        .plugins
        .iter()
        .filter(|plugin| plugin.scope == "user")
        .filter_map(|plugin| {
            let configured_enabled = configured.get(&plugin.manifest.name)?;
            (*configured_enabled != plugin.enabled)
                .then(|| (plugin.manifest.name.clone(), *configured_enabled))
        })
        .collect()
}

/// Render the text list with pending-restart annotations on user plugins whose
/// configured state differs from the running daemon.
fn plugin_list_lines_with_pending(
    discovery: &extensions::PluginDiscovery,
    pending: &BTreeMap<String, bool>,
) -> Vec<String> {
    let mut lines = Vec::new();
    if discovery.plugins.is_empty() && discovery.broken.is_empty() {
        lines.push("no plugins installed · .fcode/plugins/<name>/fcode-plugin.toml".to_string());
    }
    for plugin in &discovery.plugins {
        let mut line = format!(
            "{}  {:<9}  {:<3}  {}  {}",
            plugin.manifest.name,
            plugin.scope,
            if plugin.enabled { "on" } else { "off" },
            plugin.manifest.version,
            plugin.manifest.description
        );
        if plugin.scope == "user"
            && let Some(configured_enabled) = pending.get(&plugin.manifest.name)
        {
            line.push_str(&format!(
                "  · pending restart (configured {})",
                if *configured_enabled { "on" } else { "off" }
            ));
        }
        if let Some(reason) = &plugin.reason {
            line.push_str("  · ");
            line.push_str(reason);
        }
        lines.push(line);
    }
    for broken in &discovery.broken {
        let reason = broken.reason.replace('\n', " ");
        lines.push(format!("broken  {}  {}", broken.path, reason.trim()));
    }
    if discovery
        .plugins
        .iter()
        .any(|plugin| plugin.scope == "user" && !plugin.enabled)
    {
        lines.push(
            "off  a user plugin listed as off never runs until `fcode plugins enable <name>`"
                .to_string(),
        );
    }
    if !pending.is_empty() {
        lines.push(
            "pending  the enabled-state file differs from the running daemon; restart the daemon to apply"
                .to_string(),
        );
    }
    lines
}

/// Build the `fcode plugins list --json` payload. `enabled` keeps reflecting
/// the live daemon state, while user plugins also report `configured_enabled`
/// and `pending_restart` so scripts can see a toggle waiting for a restart.
fn plugin_list_json(
    discovery: &extensions::PluginDiscovery,
    configured: &BTreeMap<String, bool>,
) -> Result<Value, String> {
    let plugins = discovery
        .plugins
        .iter()
        .map(|plugin| {
            let mut value = serde_json::to_value(plugin).map_err(|error| error.to_string())?;
            if plugin.scope == "user"
                && let Some(object) = value.as_object_mut()
            {
                let configured_enabled = configured
                    .get(&plugin.manifest.name)
                    .copied()
                    .unwrap_or(plugin.enabled);
                object.insert("configured_enabled".to_string(), json!(configured_enabled));
                object.insert(
                    "pending_restart".to_string(),
                    json!(configured_enabled != plugin.enabled),
                );
            }
            Ok(value)
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(json!({
        "plugins": plugins,
        "broken_plugins": discovery.broken,
    }))
}

/// Fetch the running daemon's plugin overview, using the same `Api::new()` URL
/// and health check as enable/disable so list and toggle address the same
/// daemon. Returns `None` only when no daemon is reachable.
async fn daemon_plugin_overview(api: &Api) -> Result<Option<Value>, String> {
    if !api.health().await {
        return Ok(None);
    }
    api.get("/api/v1/plugins").await.map(Some)
}

/// Replace the file-derived enabled state of user plugins with the state of
/// the running daemon. Workspace plugins keep their off state and reason.
fn apply_daemon_plugin_state(discovery: &mut extensions::PluginDiscovery, overview: &Value) {
    let daemon_plugins = overview["snapshot"]["plugins"].as_array();
    for plugin in &mut discovery.plugins {
        if plugin.scope != "user" {
            continue;
        }
        let enabled = daemon_plugins
            .and_then(|plugins| {
                plugins.iter().find(|entry| {
                    entry["name"].as_str() == Some(plugin.manifest.name.as_str())
                        && entry["scope"].as_str() == Some("user")
                })
            })
            .and_then(|entry| entry["enabled"].as_bool())
            .unwrap_or(false);
        plugin.enabled = enabled;
    }
}

fn daemon_has_user_plugin(overview: &Value, name: &str) -> bool {
    overview["snapshot"]["plugins"]
        .as_array()
        .is_some_and(|plugins| {
            plugins.iter().any(|entry| {
                entry["name"].as_str() == Some(name) && entry["scope"].as_str() == Some("user")
            })
        })
}

/// Apply daemon state when available, leaving discovery unchanged when the
/// daemon is unreachable or its overview request fails.
async fn refresh_daemon_plugin_state(
    api: &Api,
    discovery: &mut extensions::PluginDiscovery,
) -> Option<String> {
    match daemon_plugin_overview(api).await {
        Ok(Some(overview)) => {
            apply_daemon_plugin_state(discovery, &overview);
            None
        }
        Ok(None) => None,
        Err(error) => Some(format!(
            "warning: daemon plugin state unavailable, showing file state: {error}"
        )),
    }
}

/// Resolve the locally discovered plugin a toggle addresses, using the same
/// user-first precedence as `set_plugin_enabled_in`.
fn local_plugin_scope<'a>(
    discovery: &'a extensions::PluginDiscovery,
    name: &str,
) -> Option<&'a str> {
    discovery
        .plugins
        .iter()
        .find(|plugin| plugin.manifest.name == name && plugin.scope == "user")
        .or_else(|| {
            discovery
                .plugins
                .iter()
                .find(|plugin| plugin.manifest.name == name)
        })
        .map(|plugin| plugin.scope.as_str())
}

/// Message printed after `fcode plugins install`; a workspace install is
/// listed but not started, so the output carries the same reason as list.
fn plugin_install_message(path: &Path, workspace: bool) -> String {
    if workspace {
        format!(
            "installed plugin at {}; {}",
            path.display(),
            extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON
        )
    } else {
        format!("installed plugin at {}", path.display())
    }
}

/// How `fcode plugins enable|disable` applied a toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluginToggleOutcome {
    /// A running daemon accepted the change through its enable/disable route.
    Daemon,
    /// No daemon answered; the shared state file was written directly.
    File,
    /// A daemon answered but did not know the plugin yet; the shared state
    /// file was written and the daemon picks it up on its next start.
    NextDaemonStart,
}

async fn toggle_plugin(
    api: &Api,
    name: &str,
    enabled: bool,
    local_scope: Option<&str>,
    save: impl FnOnce() -> Result<(), String>,
) -> Result<PluginToggleOutcome, String> {
    if local_scope == Some("workspace") {
        if enabled {
            return Err(extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON.to_string());
        }
        // A running daemon may still have the same-named user plugin loaded
        // even though local discovery only sees the workspace plugin. Its
        // disable route clears the stored user name, so a failed request leaves
        // that name in place for retry and a successful one needs no save.
        if api.health().await {
            let overview = api.get("/api/v1/plugins").await?;
            if daemon_has_user_plugin(&overview, name) {
                let path = format!("/api/v1/plugins/{}/disable", path_segment(name)?);
                match api.post(&path, json!({})).await {
                    Ok(_) => return Ok(PluginToggleOutcome::Daemon),
                    Err(error) if error.contains("plugin resource not found") => {}
                    Err(error) => return Err(error),
                }
            }
        }
        // A disable clears a stored user name even when only a same-named
        // workspace plugin is left; the save path enforces the refusal when
        // there is no stored user name to clear.
        save()?;
        return Ok(PluginToggleOutcome::File);
    }
    if api.health().await {
        if local_scope == Some("user") {
            let overview = api.get("/api/v1/plugins").await?;
            if !daemon_has_user_plugin(&overview, name) {
                save()?;
                return Ok(PluginToggleOutcome::NextDaemonStart);
            }
        }
        let action = if enabled { "enable" } else { "disable" };
        let path = format!("/api/v1/plugins/{}/{action}", path_segment(name)?);
        match api.post(&path, json!({})).await {
            Ok(_) => return Ok(PluginToggleOutcome::Daemon),
            Err(error) if error.contains("plugin resource not found") => {
                save()?;
                return Ok(PluginToggleOutcome::NextDaemonStart);
            }
            Err(error) => return Err(error),
        }
    }
    save()?;
    Ok(PluginToggleOutcome::File)
}

pub(super) fn cmd_plugins(mut args: Vec<String>) -> Result<(), String> {
    let command = args.first().cloned().unwrap_or_else(|| "list".to_string());
    if !args.is_empty() {
        args.remove(0);
    }
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    match command.as_str() {
        "list" => {
            let json = args.iter().any(|arg| arg == "--json");
            run_async(async move {
                let mut discovery = extensions::discover_plugins_detailed(&cwd);
                let configured = configured_user_plugin_state(&discovery);
                let api = Api::new()?;
                if let Some(warning) = refresh_daemon_plugin_state(&api, &mut discovery).await {
                    eprintln!("{warning}");
                }
                if json {
                    let payload = plugin_list_json(&discovery, &configured)?;
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&payload).map_err(|error| error.to_string())?
                    );
                } else {
                    let pending = pending_plugin_changes(&discovery, &configured);
                    for line in plugin_list_lines_with_pending(&discovery, &pending) {
                        println!("{line}");
                    }
                }
                Ok(())
            })?;
        }
        "panel-demo" => {
            let kind = args.first().map(String::as_str).unwrap_or("status_ledger");
            let payload = plugin_panel_demo(kind)?;
            println!(
                "{}",
                serde_json::to_string(&payload).map_err(|error| error.to_string())?
            );
        }
        "install" => {
            let url = args
                .first()
                .filter(|arg| !arg.starts_with("--"))
                .cloned()
                .ok_or("plugins install requires an https Git URL")?;
            let mut pin = None;
            let mut version = None;
            let mut sha256 = None;
            let mut workspace = false;
            let mut iter = args.into_iter().skip(1);
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--pin" => pin = Some(iter.next().ok_or("--pin requires a commit SHA")?),
                    "--version" => {
                        version = Some(iter.next().ok_or("--version requires a semver")?)
                    }
                    "--sha256" => {
                        sha256 = Some(iter.next().ok_or("--sha256 requires a hex digest")?)
                    }
                    "--workspace" => workspace = true,
                    other => return Err(format!("unknown plugins install option `{other}`")),
                }
            }
            let pin = pin.ok_or("plugins install requires --pin <40-char SHA>")?;
            let path = extensions::install_plugin_verified(
                &url,
                &pin,
                workspace.then_some(cwd.as_path()),
                version.as_deref(),
                sha256.as_deref(),
            )?;
            println!("{}", plugin_install_message(&path, workspace));
        }
        "create" => {
            let name = args
                .first()
                .filter(|arg| !arg.starts_with("--"))
                .cloned()
                .ok_or("plugins create requires a name")?;
            let mut template = "statusline".to_string();
            let mut iter = args.into_iter().skip(1);
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--template" => {
                        template = iter
                            .next()
                            .ok_or("--template requires tool|middleware|statusline")?
                    }
                    other => return Err(format!("unknown plugins create option `{other}`")),
                }
            }
            let root = fcode_provider::config_store::config_dir().join("plugins");
            let path = fcode_plugin::scaffold_plugin(&root, &name, &template)
                .map_err(|e| e.to_string())?;
            // The daemon's create API enables at once and `docs/PLUGIN_SDK.md`
            // documents the scaffold as loading immediately, so the CLI writes
            // the same user-name entry to the shared enabled-state file.
            extensions::persist_plugin_enabled(&extensions::plugin_state_path(), &name, true)?;
            println!("scaffolded plugin `{name}` at {}", path.display());
        }
        "reload" => {
            let name = args
                .first()
                .ok_or("plugins reload requires a name")?
                .clone();
            run_async(async move {
                let api = ensure_daemon().await?;
                let res = api
                    .post(
                        &format!("/api/v1/plugins/{}/reload", path_segment(&name)?),
                        json!({}),
                    )
                    .await?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
                );
                Ok(())
            })?;
        }
        "run" => {
            let name = args
                .first()
                .ok_or("plugins run requires <plugin> <command>")?
                .clone();
            let cmd = args
                .get(1)
                .ok_or("plugins run requires <plugin> <command>")?
                .clone();
            let extra = args.iter().skip(2).cloned().collect::<Vec<_>>();
            let cwd_str = cwd.display().to_string();
            run_async(async move {
                let api = ensure_daemon().await?;
                let res = api
                    .post(
                        &format!("/api/v1/plugins/{}/execute", path_segment(&name)?),
                        json!({ "command": cmd, "cwd": cwd_str, "args": extra }),
                    )
                    .await?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
                );
                Ok(())
            })?;
        }
        "enable" | "disable" => {
            let name = args
                .first()
                .cloned()
                .ok_or("plugins enable/disable requires a name")?;
            let enabled = command == "enable";
            let discovery = extensions::discover_plugins_detailed(&cwd);
            let local_scope = local_plugin_scope(&discovery, &name).map(str::to_string);
            run_async(async move {
                let api = Api::new()?;
                let save_name = name.clone();
                let save_cwd = cwd.clone();
                let outcome =
                    toggle_plugin(&api, &name, enabled, local_scope.as_deref(), move || {
                        extensions::set_plugin_enabled(&save_cwd, &save_name, enabled)
                    })
                    .await?;
                match outcome {
                    PluginToggleOutcome::Daemon | PluginToggleOutcome::File => {
                        println!("{} {name}", if enabled { "enabled" } else { "disabled" });
                    }
                    PluginToggleOutcome::NextDaemonStart if enabled => {
                        println!(
                            "enabled {name}; the running daemon does not know this plugin yet, so it starts with the next daemon start"
                        );
                    }
                    PluginToggleOutcome::NextDaemonStart => {
                        println!(
                            "disabled {name}; the running daemon does not know this plugin yet, so the change applies at the next daemon start"
                        );
                    }
                }
                Ok(())
            })?;
        }
        "inspect" => {
            let name = args.first().ok_or("plugins inspect requires a name")?;
            let discovery = extensions::discover_plugins_detailed(&cwd);
            let plugin = discovery
                .plugins
                .iter()
                .find(|plugin| plugin.manifest.name == *name)
                .ok_or_else(|| discovery.missing_message(name))?;
            println!(
                "{}",
                serde_json::to_string_pretty(plugin).map_err(|error| error.to_string())?
            );
        }
        other => return Err(format!("unknown plugins command `{other}`")),
    }
    Ok(())
}

pub(super) fn cmd_connectors(mut args: Vec<String>) -> Result<(), String> {
    let command = args.first().cloned().unwrap_or_else(|| "list".to_string());
    if !args.is_empty() {
        args.remove(0);
    }
    match command.as_str() {
        "list" => {
            if args.iter().any(|arg| arg == "--json") {
                let rows = extensions::CONNECTORS
                    .iter()
                    .map(|entry| {
                        json!({
                            "name": entry.name,
                            "description": entry.description,
                            "command": entry.command,
                            "credential_env": entry.env,
                        })
                    })
                    .collect::<Vec<_>>();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({"connectors": rows}))
                        .map_err(|error| error.to_string())?
                );
            } else {
                for entry in extensions::CONNECTORS {
                    println!(
                        "{:<11} {:<52} {}",
                        entry.name,
                        entry.description,
                        if entry.env.is_empty() {
                            "no key".to_string()
                        } else {
                            entry.env.to_string()
                        }
                    );
                }
            }
        }
        "add" => {
            let name = args
                .first()
                .cloned()
                .ok_or("connectors add requires a name")?;
            let mut scope = "global".to_string();
            let mut project = None;
            let mut iter = args.into_iter().skip(1);
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--scope" => scope = iter.next().ok_or("--scope requires global|project")?,
                    "--project" => project = Some(iter.next().ok_or("--project requires a path")?),
                    other => return Err(format!("unknown connectors add option `{other}`")),
                }
            }
            let project_path = project.as_deref().map(Path::new);
            let entry = extensions::add_connector(&name, &scope, project_path)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&entry).map_err(|error| error.to_string())?
            );
        }
        other => return Err(format!("unknown connectors command `{other}`")),
    }
    Ok(())
}

pub(super) fn cmd_workspaces(mut args: Vec<String>) -> Result<(), String> {
    let command = args.first().cloned().unwrap_or_else(|| "list".to_string());
    if !args.is_empty() {
        args.remove(0);
    }
    match command.as_str() {
        "list" => {
            if args.iter().any(|arg| arg == "--json") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "workspaces": extensions::load_workspaces()
                    }))
                    .map_err(|error| error.to_string())?
                );
            } else {
                for (index, entry) in extensions::load_workspaces().iter().enumerate() {
                    println!(
                        "{:>2}. {:<3} {}  {}",
                        index + 1,
                        if entry.pinned { "pin" } else { "" },
                        entry.name,
                        entry.path
                    );
                }
            }
        }
        "add" => {
            let path = args
                .first()
                .ok_or("workspaces add requires a path")?
                .clone();
            extensions::remember_workspace(
                Path::new(&path),
                args.iter().any(|arg| arg == "--pin"),
            )?;
            println!("remembered {path}");
        }
        "open" => {
            let target = args
                .first()
                .ok_or("workspaces open requires an index or path")?;
            let path = target
                .parse::<usize>()
                .ok()
                .and_then(|index| {
                    extensions::load_workspaces()
                        .get(index.saturating_sub(1))
                        .cloned()
                })
                .map(|entry| PathBuf::from(entry.path))
                .unwrap_or_else(|| PathBuf::from(target));
            return run_tui(vec!["--cwd".to_string(), path.display().to_string()]);
        }
        other => return Err(format!("unknown workspaces command `{other}`")),
    }
    Ok(())
}

pub(super) fn cmd_mcp(mut args: Vec<String>) -> Result<(), String> {
    let path = data_dir().join("mcp.json");
    let Some(command) = args.first().cloned() else {
        return Err(
            "mcp requires list|presets|bridges|install|add|remove|toggle|inspect|serve".to_string(),
        );
    };
    args.remove(0);
    if command == "serve" || command == "--preset" || command == "--list-presets" {
        let mut forwarded = args;
        if command != "serve" {
            forwarded.insert(0, command);
        }
        return exec_sibling("fcode-mcp", &forwarded);
    }
    let mut servers = load_mcp(&path)?;
    match command.as_str() {
        "presets" => {
            for preset in fcode_mcp::Preset::all() {
                println!("{:<20} {}", preset.as_str(), preset.description());
            }
        }
        "bridges" => {
            println!("planned companion repositories (NOT shipped with fcode):");
            for bridge in fcode_mcp::planned_bridges() {
                println!(
                    "{:<16} {:<8} {}",
                    bridge.name,
                    format!("{:?}", bridge.status).to_ascii_lowercase(),
                    bridge.command_line().unwrap_or_default()
                );
            }
            println!(
                "install a validated third-party manifest with `fcode mcp install --manifest <path>`"
            );
        }
        "install" => {
            let mut preset = None;
            let mut manifest = None;
            let mut version = None;
            let mut sha256 = None;
            let mut iter = args.into_iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--preset" => preset = Some(iter.next().ok_or("--preset requires a name")?),
                    "--manifest" => {
                        manifest = Some(iter.next().ok_or("--manifest requires a path")?)
                    }
                    "--version" => {
                        version = Some(iter.next().ok_or("--version requires a semver")?)
                    }
                    "--sha256" => {
                        sha256 = Some(iter.next().ok_or("--sha256 requires a hex digest")?)
                    }
                    other if preset.is_none() && manifest.is_none() => {
                        preset = Some(other.to_string())
                    }
                    other => return Err(format!("unknown mcp install option `{other}`")),
                }
            }
            let (name, command_line) = if let Some(manifest_path) = manifest {
                if let Some(expected) = sha256.as_deref() {
                    let actual = extensions::sha256_file_hex(Path::new(&manifest_path))?;
                    let expected = expected.trim().to_ascii_lowercase();
                    if actual != expected {
                        return Err(format!(
                            "MCP manifest sha256 mismatch: expected {expected}, got {actual}"
                        ));
                    }
                }
                let bridge = fcode_mcp::load_manifest(Path::new(&manifest_path))?;
                if let Some(expected) = version.as_deref()
                    && bridge.version != expected
                {
                    return Err(format!(
                        "MCP manifest version mismatch: expected {expected}, got {}",
                        bridge.version
                    ));
                }
                let name = bridge.name.clone();
                (name, bridge.command_line()?)
            } else {
                if version.is_some() || sha256.is_some() {
                    return Err("--version and --sha256 pins require --manifest <path>".to_string());
                }
                let name = preset.ok_or(
                    "mcp install requires a native preset name or --manifest <path>; companion bridge repositories are planned, not bundled",
                )?;
                let preset = name.parse::<fcode_mcp::Preset>()?;
                (
                    preset.as_str().to_string(),
                    format!(
                        "fcode-mcp --preset {} --root {}",
                        preset.as_str(),
                        std::env::current_dir()
                            .map_err(|error| error.to_string())?
                            .display()
                    ),
                )
            };
            servers.retain(|server| server["name"].as_str() != Some(name.as_str()));
            servers.push(json!({
                "name": name,
                "command": command_line,
                "scope": "global",
                "project": null,
                "enabled": true,
            }));
            save_mcp(&path, &servers)?;
            println!("installed {name}");
        }
        "list" => {
            for preset in fcode_mcp::Preset::all() {
                let name = preset.as_str();
                let overridden = servers.iter().find(|s| s["name"].as_str() == Some(name));
                let enabled = overridden
                    .and_then(|s| s["enabled"].as_bool())
                    .unwrap_or(true);
                println!(
                    "{}  {:<3}  {:<7}  fcode-mcp --preset {}",
                    name,
                    if enabled { "on" } else { "off" },
                    "builtin",
                    name,
                );
            }
            for server in &servers {
                let name = server["name"].as_str().unwrap_or("");
                if fcode_mcp::Preset::all().iter().any(|p| p.as_str() == name) {
                    continue;
                }
                println!(
                    "{}  {:<3}  {:<7}  {}",
                    name,
                    if server["enabled"].as_bool().unwrap_or(false) {
                        "on"
                    } else {
                        "off"
                    },
                    server["scope"].as_str().unwrap_or("global"),
                    server["command"].as_str().unwrap_or("")
                );
            }
        }
        "add-connector" => {
            let name = args
                .first()
                .cloned()
                .ok_or("mcp add-connector requires a connector name")?;
            let mut scope = "global".to_string();
            let mut project = None;
            let mut iter = args.into_iter().skip(1);
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--scope" => scope = iter.next().ok_or("--scope requires global|project")?,
                    "--project" => project = Some(iter.next().ok_or("--project requires a path")?),
                    other => return Err(format!("unknown add-connector option `{other}`")),
                }
            }
            let entry =
                extensions::add_connector(&name, &scope, project.as_deref().map(Path::new))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&entry).map_err(|error| error.to_string())?
            );
        }
        "add" => {
            let name = args.first().cloned().ok_or("mcp add requires a name")?;
            let mut command = None;
            let mut scope = "global".to_string();
            let mut project = None;
            let mut iter = args.into_iter().skip(1);
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--command" => command = Some(iter.next().ok_or("--command requires a value")?),
                    "--scope" => scope = iter.next().ok_or("--scope requires global|project")?,
                    "--project" => project = Some(iter.next().ok_or("--project requires a path")?),
                    other => return Err(format!("unknown mcp add option `{other}`")),
                }
            }
            if scope == "project" && project.is_none() {
                return Err("project-scoped MCP servers require --project".to_string());
            }
            servers.retain(|server| server["name"].as_str() != Some(name.as_str()));
            servers.push(json!({
                "name": name,
                "command": command.ok_or("--command is required")?,
                "scope": scope,
                "project": project,
                "enabled": true,
            }));
            save_mcp(&path, &servers)?;
            println!("added {name}");
        }
        "remove" => {
            let name = args.first().ok_or("mcp remove requires a name")?;
            let before = servers.len();
            servers.retain(|server| server["name"].as_str() != Some(name.as_str()));
            if servers.len() == before {
                return Err(format!("unknown MCP server `{name}`"));
            }
            save_mcp(&path, &servers)?;
            println!("removed {name}");
        }
        "toggle" => {
            let name = args.first().ok_or("mcp toggle requires a name")?;
            let mut found = false;
            for server in &mut servers {
                if server["name"].as_str() == Some(name.as_str()) {
                    let enabled = !server["enabled"].as_bool().unwrap_or(false);
                    server["enabled"] = json!(enabled);
                    found = true;
                    println!("{} {}", if enabled { "enabled" } else { "disabled" }, name);
                }
            }
            if !found {
                return Err(format!("unknown MCP server `{name}`"));
            }
            save_mcp(&path, &servers)?;
        }
        "inspect" => {
            let name = args.first().ok_or("mcp inspect requires a name")?;
            let server = servers
                .iter()
                .find(|server| server["name"].as_str() == Some(name.as_str()))
                .ok_or_else(|| format!("unknown MCP server `{name}`"))?;
            println!(
                "{}",
                serde_json::to_string_pretty(server).unwrap_or_default()
            );
        }
        other => return Err(format!("unknown mcp command `{other}`")),
    }
    Ok(())
}

fn load_mcp(path: &Path) -> Result<Vec<Value>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    Ok(value["servers"].as_array().cloned().unwrap_or_default())
}

fn save_mcp(path: &Path, servers: &[Value]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(&json!({"servers": servers}))
        .map_err(|error| error.to_string())?;
    std::fs::write(path, text).map_err(|error| error.to_string())
}

pub(super) async fn cmd_commands(mut args: Vec<String>) -> Result<(), String> {
    let command = args.first().cloned().unwrap_or_else(|| "list".to_string());
    if !args.is_empty() {
        args.remove(0);
    }
    let api = ensure_daemon().await?;
    match command.as_str() {
        "list" => {
            let res = api.get("/api/v1/commands").await?;
            if args.iter().any(|arg| arg == "--json") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
                );
            } else {
                let commands = res["commands"].as_array().cloned().unwrap_or_default();
                if commands.is_empty() {
                    println!("no plugin slash commands registered");
                }
                for entry in commands {
                    println!(
                        "{:<18} {:<20} {}",
                        entry["name"].as_str().unwrap_or(""),
                        entry["plugin"].as_str().unwrap_or(""),
                        entry["description"].as_str().unwrap_or("")
                    );
                }
            }
        }
        "run" => {
            let name = args
                .first()
                .ok_or("commands run requires <slash-command>")?;
            let command = if name.starts_with('/') {
                name.clone()
            } else {
                format!("/{name}")
            };
            let rest = args.into_iter().skip(1).collect::<Vec<_>>();
            let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
            let res = api
                .post(
                    "/api/v1/commands/run",
                    json!({
                        "command": command,
                        "args": rest,
                        "cwd": cwd.display().to_string(),
                    }),
                )
                .await?;
            if let Some(output) = res["output"].as_str() {
                print!("{output}");
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
                );
            }
        }
        other => return Err(format!("unknown commands command `{other}`")),
    }
    Ok(())
}

/// Cross-platform sample payloads for the shared declarative panel contract.
fn plugin_panel_demo(kind: &str) -> Result<Value, String> {
    match kind {
        "status_ledger" => Ok(json!({
            "schema_version": 1,
            "kind": "status_ledger",
            "badge": {"label": "ready", "tone": "ok"},
            "items": [
                {"label": "Pipeline", "value": "example", "tone": "accent"},
                {"label": "Checks", "value": "3/3", "tone": "ok"}
            ]
        })),
        "key_value" => Ok(json!({
            "schema_version": 1,
            "kind": "key_value",
            "entries": [
                {"key": "Vertical", "value": "example"},
                {"key": "Status", "value": "active"}
            ]
        })),
        "table" => Ok(json!({
            "schema_version": 1,
            "kind": "table",
            "columns": ["Name", "State"],
            "rows": [["alpha", "done"], ["beta", "pending"]],
            "empty_text": "No rows"
        })),
        "log_stream" => Ok(json!({
            "schema_version": 1,
            "kind": "log_stream",
            "lines": [
                {"ts": "t0", "level": "info", "text": "vertical panel demo"},
                {"ts": "t1", "level": "warn", "text": "sample warning"}
            ]
        })),
        "action_bar" => Ok(json!({
            "schema_version": 1,
            "kind": "action_bar",
            "actions": [
                {"id": "refresh", "label": "Refresh", "command": "status_json", "args": []}
            ]
        })),
        other => Err(format!(
            "unknown panel demo kind `{other}`; use status_ledger, key_value, table, log_stream, or action_bar"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(name: &str, enabled: bool) -> extensions::Plugin {
        extensions::Plugin {
            manifest: fcode_plugin::parse_manifest(&format!(
                "name = \"{name}\"\nversion = \"1.0.0\"\ndescription = \"List fixture\"\ncapabilities = [\"commands.register\"]\n\n[[commands]]\nname = \"hello\"\ndescription = \"Hello\"\nexecutable = \"echo\"\n"
            ))
            .expect("manifest"),
            path: format!("/plugins/{name}"),
            root: PathBuf::from(format!("/plugins/{name}")),
            scope: "user".to_string(),
            enabled,
            reason: None,
        }
    }

    fn listed_workspace(name: &str) -> extensions::Plugin {
        extensions::Plugin {
            scope: "workspace".to_string(),
            enabled: false,
            reason: Some(extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON.to_string()),
            ..listed(name, false)
        }
    }

    #[test]
    fn only_broken_plugins_is_not_reported_as_none_installed() {
        let discovery = extensions::PluginDiscovery {
            plugins: Vec::new(),
            broken: vec![extensions::BrokenPlugin {
                path: "/plugins/ghost/fcode-plugin.toml".to_string(),
                name: None,
                reason: "invalid TOML".to_string(),
            }],
        };
        let lines = plugin_list_lines(&discovery);
        assert!(
            lines.iter().any(|line| line.starts_with("broken ")),
            "{lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.starts_with("no plugins installed")),
            "a directory full of broken manifests must not say none are installed: {lines:?}"
        );
    }

    #[test]
    fn empty_state_still_prints_the_hint_and_off_plugins_show_the_command() {
        let lines = plugin_list_lines(&extensions::PluginDiscovery::default());
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("no plugins installed"), "{lines:?}");

        let discovery = extensions::PluginDiscovery {
            plugins: vec![listed("quiet", false), listed("loud", true)],
            broken: Vec::new(),
        };
        let lines = plugin_list_lines(&discovery);
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("quiet") && line.contains("off"))
        );
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("loud") && line.contains("on"))
        );
        assert!(
            lines
                .last()
                .is_some_and(|line| line.contains("fcode plugins enable <name>")),
            "off plugins must show how to enable them: {lines:?}"
        );

        // Everything enabled: no hint.
        let discovery = extensions::PluginDiscovery {
            plugins: vec![listed("loud", true)],
            broken: Vec::new(),
        };
        let lines = plugin_list_lines(&discovery);
        assert_eq!(lines.len(), 1, "{lines:?}");
    }

    #[test]
    fn workspace_plugins_list_as_off_with_the_reason_and_no_enable_hint() {
        let discovery = extensions::PluginDiscovery {
            plugins: vec![listed_workspace("repo-only")],
            broken: Vec::new(),
        };
        let lines = plugin_list_lines(&discovery);
        assert!(
            lines.iter().any(|line| {
                line.starts_with("repo-only")
                    && line.contains("workspace")
                    && line.contains("off")
                    && line.contains(extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON)
            }),
            "workspace plugin line must show off and the exact reason: {lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.contains("fcode plugins enable <name>")),
            "a workspace plugin cannot be enabled, so no enable hint may be printed: {lines:?}"
        );

        let json = serde_json::to_value(&discovery.plugins[0]).expect("json");
        assert_eq!(json["enabled"], json!(false));
        assert_eq!(
            json["reason"],
            json!(extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON)
        );
    }

    #[test]
    fn workspace_install_message_prints_the_not_started_reason() {
        let message = plugin_install_message(Path::new("/repo/.fcode/plugins/demo"), true);
        assert!(
            message.contains(extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON),
            "{message}"
        );
        let user = plugin_install_message(Path::new("/plugins/demo"), false);
        assert_eq!(user, "installed plugin at /plugins/demo");
    }

    #[test]
    fn list_shows_pending_restart_when_configured_state_differs_from_daemon() {
        let mut discovery = extensions::PluginDiscovery {
            plugins: vec![listed("quiet", false), listed("loud", true)],
            broken: Vec::new(),
        };
        let configured = configured_user_plugin_state(&discovery);
        let overview = json!({
            "snapshot": { "plugins": [
                { "name": "quiet", "scope": "user", "enabled": true },
                { "name": "loud", "scope": "user", "enabled": false }
            ] }
        });
        apply_daemon_plugin_state(&mut discovery, &overview);
        let pending = pending_plugin_changes(&discovery, &configured);
        assert_eq!(pending.get("quiet"), Some(&false));
        assert_eq!(pending.get("loud"), Some(&true));

        let lines = plugin_list_lines_with_pending(&discovery, &pending);
        let quiet = lines
            .iter()
            .find(|line| line.starts_with("quiet"))
            .expect("quiet line");
        assert!(
            quiet.contains("on")
                && quiet.contains("pending restart")
                && quiet.contains("configured off"),
            "quiet must show live daemon state and pending configured off: {quiet}"
        );
        let loud = lines
            .iter()
            .find(|line| line.starts_with("loud"))
            .expect("loud line");
        assert!(
            loud.contains("off")
                && loud.contains("pending restart")
                && loud.contains("configured on"),
            "loud must show live daemon state and pending configured on: {loud}"
        );
        assert!(
            lines
                .last()
                .is_some_and(|line| line.starts_with("pending  ")),
            "the summary must tell the user to restart the daemon: {lines:?}"
        );

        let payload = plugin_list_json(&discovery, &configured).expect("json");
        let plugins = payload["plugins"].as_array().expect("plugins array");
        let quiet_json = plugins
            .iter()
            .find(|plugin| plugin["manifest"]["name"] == "quiet")
            .expect("quiet json");
        assert_eq!(quiet_json["enabled"], json!(true));
        assert_eq!(quiet_json["configured_enabled"], json!(false));
        assert_eq!(quiet_json["pending_restart"], json!(true));
        let loud_json = plugins
            .iter()
            .find(|plugin| plugin["manifest"]["name"] == "loud")
            .expect("loud json");
        assert_eq!(loud_json["enabled"], json!(false));
        assert_eq!(loud_json["configured_enabled"], json!(true));
        assert_eq!(loud_json["pending_restart"], json!(true));
    }

    #[test]
    fn workspace_plugin_never_gets_a_same_named_user_plugins_pending_annotation() {
        let mut discovery = extensions::PluginDiscovery {
            plugins: vec![listed_workspace("twin"), listed("twin", false)],
            broken: Vec::new(),
        };
        let configured = configured_user_plugin_state(&discovery);
        let overview = json!({
            "snapshot": { "plugins": [
                { "name": "twin", "scope": "user", "enabled": true }
            ] }
        });
        apply_daemon_plugin_state(&mut discovery, &overview);
        let pending = pending_plugin_changes(&discovery, &configured);
        assert_eq!(pending.get("twin"), Some(&false));

        let lines = plugin_list_lines_with_pending(&discovery, &pending);
        let workspace = lines
            .iter()
            .find(|line| line.starts_with("twin  workspace"))
            .expect("workspace line");
        assert!(
            !workspace.contains("pending restart"),
            "a workspace plugin must never inherit a same-named user plugin's pending state: {workspace}"
        );
        let user = lines
            .iter()
            .find(|line| line.starts_with("twin  user"))
            .expect("user line");
        assert!(
            user.contains("pending restart") && user.contains("configured off"),
            "the user plugin must still show its pending restart: {user}"
        );
    }

    #[test]
    fn list_reports_no_pending_restart_when_file_and_daemon_agree() {
        let mut discovery = extensions::PluginDiscovery {
            plugins: vec![listed("quiet", true)],
            broken: Vec::new(),
        };
        let configured = configured_user_plugin_state(&discovery);
        let overview = json!({
            "snapshot": { "plugins": [
                { "name": "quiet", "scope": "user", "enabled": true }
            ] }
        });
        apply_daemon_plugin_state(&mut discovery, &overview);
        let pending = pending_plugin_changes(&discovery, &configured);
        assert!(pending.is_empty(), "{pending:?}");
        let lines = plugin_list_lines_with_pending(&discovery, &pending);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(!lines[0].contains("pending"), "{lines:?}");
        let payload = plugin_list_json(&discovery, &configured).expect("json");
        let quiet_json = &payload["plugins"][0];
        assert_eq!(quiet_json["enabled"], json!(true));
        assert_eq!(quiet_json["configured_enabled"], json!(true));
        assert_eq!(quiet_json["pending_restart"], json!(false));
    }

    #[tokio::test]
    async fn list_takes_enabled_state_from_a_running_daemon() {
        use axum::http::StatusCode;
        use axum::routing::get;
        use axum::{Json, Router};

        let app = Router::new()
            .route("/healthz", get(|| async { Json(json!({ "ok": true })) }))
            .route(
                "/api/v1/plugins",
                get(|| async {
                    (
                        StatusCode::OK,
                        Json(json!({
                            "snapshot": {
                                "plugins": [
                                    {
                                        "name": "quiet",
                                        "scope": "user",
                                        "enabled": true
                                    },
                                    {
                                        "name": "loud",
                                        "scope": "user",
                                        "enabled": false
                                    },
                                    {
                                        "name": "repo-only",
                                        "scope": "workspace",
                                        "enabled": true
                                    }
                                ]
                            }
                        })),
                    )
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test listener");
        let addr = listener.local_addr().expect("listener addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let api = Api::with_base(format!("http://{addr}")).expect("api");

        // File states disagree with the daemon; the daemon state must win for
        // user plugins, while a workspace plugin stays off with its reason.
        let mut discovery = extensions::PluginDiscovery {
            plugins: vec![
                listed("quiet", false),
                listed("loud", true),
                listed_workspace("repo-only"),
            ],
            broken: Vec::new(),
        };
        let overview = daemon_plugin_overview(&api)
            .await
            .expect("daemon overview")
            .expect("daemon reachable");
        apply_daemon_plugin_state(&mut discovery, &overview);
        let quiet = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "quiet")
            .expect("quiet");
        assert!(quiet.enabled, "list must follow the running daemon");
        let loud = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "loud")
            .expect("loud");
        assert!(!loud.enabled, "list must follow the running daemon");
        let repo = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "repo-only")
            .expect("repo-only");
        assert!(!repo.enabled);
        assert_eq!(
            repo.reason.as_deref(),
            Some(extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON)
        );
        server.abort();
    }

    #[tokio::test]
    async fn list_falls_back_to_file_state_when_no_daemon_runs() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind silent listener");
        let addr = listener.local_addr().expect("listener addr");
        let api = Api::with_base(format!("http://{addr}")).expect("api");
        assert!(
            daemon_plugin_overview(&api)
                .await
                .expect("health failure is not an error")
                .is_none(),
            "an unreachable daemon must leave file-derived state in place"
        );
        drop(listener);
    }

    async fn spawn_plugin_daemon(
        error: Option<&'static str>,
    ) -> (Api, tokio::task::JoinHandle<()>) {
        spawn_plugin_daemon_with_plugins(error, json!([])).await
    }

    async fn spawn_plugin_daemon_with_plugins(
        error: Option<&'static str>,
        plugins: Value,
    ) -> (Api, tokio::task::JoinHandle<()>) {
        use axum::extract::Path as AxumPath;
        use axum::http::StatusCode;
        use axum::routing::{get, post};
        use axum::{Json, Router};

        let handler = move |AxumPath(_name): AxumPath<String>| {
            let error = error.map(str::to_string);
            async move {
                match error {
                    Some(error) => (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "ok": false, "error": error })),
                    ),
                    None => (StatusCode::OK, Json(json!({ "ok": true }))),
                }
            }
        };
        let overview = json!({ "snapshot": { "plugins": plugins } });
        let app = Router::new()
            .route("/healthz", get(|| async { Json(json!({ "ok": true })) }))
            .route(
                "/api/v1/plugins",
                get({
                    let overview = overview.clone();
                    move || {
                        let overview = overview.clone();
                        async move { Json(overview) }
                    }
                }),
            )
            .route("/api/v1/plugins/{name}/enable", post(handler))
            .route("/api/v1/plugins/{name}/disable", post(handler));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test listener");
        let addr = listener.local_addr().expect("listener addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let api = Api::with_base(format!("http://{addr}")).expect("api");
        (api, server)
    }

    #[test]
    fn local_plugin_scope_uses_user_first_precedence() {
        let both = extensions::PluginDiscovery {
            plugins: vec![listed_workspace("twin"), listed("twin", false)],
            broken: Vec::new(),
        };
        assert_eq!(local_plugin_scope(&both, "twin"), Some("user"));
        let workspace_only = extensions::PluginDiscovery {
            plugins: vec![listed_workspace("twin")],
            broken: Vec::new(),
        };
        assert_eq!(
            local_plugin_scope(&workspace_only, "twin"),
            Some("workspace")
        );
        assert_eq!(local_plugin_scope(&workspace_only, "missing"), None);
    }

    #[test]
    fn list_ignores_builtin_state_for_unloaded_user_plugin_same_name() {
        let mut discovery = extensions::PluginDiscovery {
            plugins: vec![listed("custom-statusline-plugin", false)],
            broken: Vec::new(),
        };
        let overview = json!({
            "snapshot": { "plugins": [
                {
                    "name": "custom-statusline-plugin",
                    "scope": "builtin",
                    "enabled": true
                }
            ]}
        });
        apply_daemon_plugin_state(&mut discovery, &overview);
        assert!(
            !discovery.plugins[0].enabled,
            "a builtin record must not enable an unloaded user plugin with the same name"
        );
    }

    #[tokio::test]
    async fn list_warns_and_keeps_file_state_when_daemon_overview_fails() {
        use axum::http::StatusCode;
        use axum::routing::get;
        use axum::{Json, Router};

        let app = Router::new()
            .route("/healthz", get(|| async { Json(json!({ "ok": true })) }))
            .route(
                "/api/v1/plugins",
                get(|| async { (StatusCode::INTERNAL_SERVER_ERROR, "overview failed") }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test listener");
        let addr = listener.local_addr().expect("listener addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let api = Api::with_base(format!("http://{addr}")).expect("api");
        let mut discovery = extensions::PluginDiscovery {
            plugins: vec![listed("quiet", true)],
            broken: Vec::new(),
        };
        let warning = refresh_daemon_plugin_state(&api, &mut discovery)
            .await
            .expect("overview failure must return a warning");
        assert!(
            warning.contains("daemon plugin state unavailable") && warning.contains("file state"),
            "{warning}"
        );
        assert!(
            discovery.plugins[0].enabled,
            "the file-derived state must remain when the overview fails"
        );
        server.abort();
    }

    #[tokio::test]
    async fn toggle_uses_a_running_daemon_instead_of_writing_the_file() {
        let (api, server) = spawn_plugin_daemon_with_plugins(
            None,
            json!([{ "name": "known", "scope": "user", "enabled": false }]),
        )
        .await;
        let outcome = toggle_plugin(&api, "known", true, Some("user"), || {
            Err("the shared state file must not be touched".to_string())
        })
        .await
        .expect("daemon toggle");
        assert_eq!(outcome, PluginToggleOutcome::Daemon);
        server.abort();
    }

    #[tokio::test]
    async fn toggle_of_plugin_unknown_to_the_daemon_writes_the_file_for_next_start() {
        let (api, server) = spawn_plugin_daemon(Some("plugin resource not found: fresh")).await;
        let saved = std::cell::Cell::new(false);
        let outcome = toggle_plugin(&api, "fresh", true, None, || {
            saved.set(true);
            Ok(())
        })
        .await
        .expect("fallback toggle");
        assert_eq!(outcome, PluginToggleOutcome::NextDaemonStart);
        assert!(saved.get());
        server.abort();
    }

    #[tokio::test]
    async fn toggle_of_unloaded_user_plugin_with_builtin_twin_writes_state_for_next_start() {
        let (api, server) = spawn_plugin_daemon_with_plugins(
            None,
            json!([{
                "name": "custom-statusline-plugin",
                "scope": "builtin",
                "enabled": true
            }]),
        )
        .await;
        let saved = std::cell::Cell::new(false);
        let outcome = toggle_plugin(&api, "custom-statusline-plugin", true, Some("user"), || {
            saved.set(true);
            Ok(())
        })
        .await
        .expect("unloaded user plugin falls back to the state file");
        assert_eq!(outcome, PluginToggleOutcome::NextDaemonStart);
        assert!(
            saved.get(),
            "the intended user plugin state must be persisted"
        );
        server.abort();
    }

    #[tokio::test]
    async fn toggle_refuses_workspace_enable_before_calling_the_daemon() {
        let (api, server) = spawn_plugin_daemon(None).await;
        let saved = std::cell::Cell::new(false);
        let error = toggle_plugin(
            &api,
            "custom-statusline-plugin",
            true,
            Some("workspace"),
            || {
                saved.set(true);
                Ok(())
            },
        )
        .await
        .expect_err("workspace plugins cannot be enabled");
        assert_eq!(error, extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON);
        assert!(
            !saved.get(),
            "a refused workspace enable must not write state"
        );
        server.abort();
    }

    #[tokio::test]
    async fn toggle_workspace_disable_delegates_to_save_to_clear_a_stored_user_name() {
        let (api, server) = spawn_plugin_daemon(None).await;
        let saved = std::cell::Cell::new(false);
        let outcome = toggle_plugin(
            &api,
            "custom-statusline-plugin",
            false,
            Some("workspace"),
            || {
                saved.set(true);
                Ok(())
            },
        )
        .await
        .expect("a stored user name can be cleared through the save path");
        assert_eq!(outcome, PluginToggleOutcome::File);
        assert!(saved.get());

        let error = toggle_plugin(
            &api,
            "custom-statusline-plugin",
            false,
            Some("workspace"),
            || Err(extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON.to_string()),
        )
        .await
        .expect_err("with no stored user name the save path refuses the workspace toggle");
        assert_eq!(error, extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON);
        server.abort();
    }

    #[tokio::test]
    async fn toggle_workspace_disable_still_disables_a_loaded_user_plugin_in_the_daemon() {
        use axum::extract::Path as AxumPath;
        use axum::routing::{get, post};
        use axum::{Json, Router};
        use std::sync::{Arc, Mutex};

        let disabled = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new()
            .route("/healthz", get(|| async { Json(json!({ "ok": true })) }))
            .route(
                "/api/v1/plugins",
                get(|| async {
                    Json(json!({
                        "snapshot": {
                            "plugins": [
                                { "name": "twin", "scope": "user", "enabled": true }
                            ]
                        }
                    }))
                }),
            )
            .route(
                "/api/v1/plugins/{name}/disable",
                post({
                    let disabled = Arc::clone(&disabled);
                    move |AxumPath(name): AxumPath<String>| {
                        let disabled = Arc::clone(&disabled);
                        async move {
                            disabled.lock().expect("lock").push(name);
                            Json(json!({ "ok": true }))
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test listener");
        let addr = listener.local_addr().expect("listener addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let api = Api::with_base(format!("http://{addr}")).expect("api");

        let saved = std::cell::Cell::new(false);
        let outcome = toggle_plugin(&api, "twin", false, Some("workspace"), || {
            saved.set(true);
            Err("save must not run after a daemon disable".to_string())
        })
        .await
        .expect("the loaded user plugin must be disabled in the daemon");
        assert_eq!(outcome, PluginToggleOutcome::Daemon);
        assert!(
            !saved.get(),
            "the daemon disable route already clears the stored user name"
        );
        assert_eq!(*disabled.lock().expect("lock"), vec!["twin".to_string()]);
        server.abort();
    }

    #[tokio::test]
    async fn toggle_workspace_disable_refuses_dot_names() {
        for name in [".", ".."] {
            let (api, server) = spawn_plugin_daemon_with_plugins(
                None,
                json!([{ "name": name, "scope": "user", "enabled": true }]),
            )
            .await;
            let error = toggle_plugin(&api, name, false, Some("workspace"), || Ok(()))
                .await
                .expect_err("a dot name must not reach the request path");
            assert_eq!(error, format!("invalid id `{name}`"));
            server.abort();
        }
    }

    #[tokio::test]
    async fn toggle_workspace_disable_retry_succeeds_after_daemon_overview_error() {
        use axum::extract::Path as AxumPath;
        use axum::http::StatusCode;
        use axum::routing::{get, post};
        use axum::{Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        let overview_calls = Arc::new(AtomicUsize::new(0));
        let disabled = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new()
            .route("/healthz", get(|| async { Json(json!({ "ok": true })) }))
            .route(
                "/api/v1/plugins",
                get({
                    let overview_calls = Arc::clone(&overview_calls);
                    move || {
                        let overview_calls = Arc::clone(&overview_calls);
                        async move {
                            if overview_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                                Err((StatusCode::INTERNAL_SERVER_ERROR, "overview failed"))
                            } else {
                                Ok(Json(json!({
                                    "snapshot": {
                                        "plugins": [
                                            { "name": "twin", "scope": "user", "enabled": true }
                                        ]
                                    }
                                })))
                            }
                        }
                    }
                }),
            )
            .route(
                "/api/v1/plugins/{name}/disable",
                post({
                    let disabled = Arc::clone(&disabled);
                    move |AxumPath(name): AxumPath<String>| {
                        let disabled = Arc::clone(&disabled);
                        async move {
                            disabled.lock().expect("lock").push(name);
                            Json(json!({ "ok": true }))
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test listener");
        let addr = listener.local_addr().expect("listener addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let api = Api::with_base(format!("http://{addr}")).expect("api");

        let saved = std::cell::Cell::new(false);
        let error = toggle_plugin(&api, "twin", false, Some("workspace"), || {
            saved.set(true);
            Ok(())
        })
        .await
        .expect_err("the overview failure must surface");
        assert!(error.contains("overview failed"), "{error}");
        assert!(
            !saved.get(),
            "a failed daemon request must keep the stored user name for retry"
        );
        assert!(disabled.lock().expect("lock").is_empty());

        let outcome = toggle_plugin(&api, "twin", false, Some("workspace"), || {
            saved.set(true);
            Err("save must not run after a daemon disable".to_string())
        })
        .await
        .expect("the retry must disable the live user plugin");
        assert_eq!(outcome, PluginToggleOutcome::Daemon);
        assert!(
            !saved.get(),
            "the daemon disable route already clears the stored user name"
        );
        assert_eq!(*disabled.lock().expect("lock"), vec!["twin".to_string()]);
        server.abort();
    }

    #[tokio::test]
    async fn toggle_workspace_disable_retry_succeeds_after_daemon_disable_error() {
        use axum::extract::Path as AxumPath;
        use axum::http::StatusCode;
        use axum::routing::{get, post};
        use axum::{Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        let disable_calls = Arc::new(AtomicUsize::new(0));
        let disabled = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new()
            .route("/healthz", get(|| async { Json(json!({ "ok": true })) }))
            .route(
                "/api/v1/plugins",
                get(|| async {
                    Json(json!({
                        "snapshot": {
                            "plugins": [
                                { "name": "twin", "scope": "user", "enabled": true }
                            ]
                        }
                    }))
                }),
            )
            .route(
                "/api/v1/plugins/{name}/disable",
                post({
                    let disable_calls = Arc::clone(&disable_calls);
                    let disabled = Arc::clone(&disabled);
                    move |AxumPath(name): AxumPath<String>| {
                        let disable_calls = Arc::clone(&disable_calls);
                        let disabled = Arc::clone(&disabled);
                        async move {
                            if disable_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                                Err((StatusCode::INTERNAL_SERVER_ERROR, "disable failed"))
                            } else {
                                disabled.lock().expect("lock").push(name);
                                Ok(Json(json!({ "ok": true })))
                            }
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test listener");
        let addr = listener.local_addr().expect("listener addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let api = Api::with_base(format!("http://{addr}")).expect("api");

        let saved = std::cell::Cell::new(false);
        let error = toggle_plugin(&api, "twin", false, Some("workspace"), || {
            saved.set(true);
            Ok(())
        })
        .await
        .expect_err("the disable failure must surface");
        assert!(error.contains("disable failed"), "{error}");
        assert!(
            !saved.get(),
            "a failed disable must keep the stored user name for retry"
        );

        let outcome = toggle_plugin(&api, "twin", false, Some("workspace"), || {
            saved.set(true);
            Err("save must not run after a daemon disable".to_string())
        })
        .await
        .expect("the retry must disable the live user plugin");
        assert_eq!(outcome, PluginToggleOutcome::Daemon);
        assert!(
            !saved.get(),
            "the daemon disable route already clears the stored user name"
        );
        assert_eq!(*disabled.lock().expect("lock"), vec!["twin".to_string()]);
        server.abort();
    }

    #[tokio::test]
    async fn toggle_without_a_daemon_writes_the_file() {
        // Bind and hold a listener without serving HTTP so health times out.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind silent listener");
        let addr = listener.local_addr().expect("listener addr");
        let api = Api::with_base(format!("http://{addr}")).expect("api");
        let saved = std::cell::Cell::new(false);
        let outcome = toggle_plugin(&api, "quiet", false, None, || {
            saved.set(true);
            Ok(())
        })
        .await
        .expect("file toggle");
        assert_eq!(outcome, PluginToggleOutcome::File);
        assert!(saved.get());
        drop(listener);
    }
}
