// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use super::*;
use ext as extensions;

pub(super) fn cmd_bench(args: Vec<String>) -> Result<(), String> {
    let json = args.iter().any(|arg| arg == "--json");
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let results = extensions::run_micro_bench(&cwd)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "version": fcode_protocol::PROTOCOL_VERSION,
                "workspace": cwd.display().to_string(),
                "results": results,
            }))
            .map_err(|error| error.to_string())?
        );
    } else {
        println!(
            "fcode {} · local micro-benchmarks",
            fcode_protocol::PROTOCOL_VERSION
        );
        println!("{:<26} {:>12}  unit", "metric", "value");
        for result in results {
            println!(
                "{:<26} {:>12.3}  {}",
                result.name, result.value, result.unit
            );
        }
        println!(
            "methodology: 20k-line fixture, 200 atomic LINE#HASH edits, 5 nucleo searches; \
             run scripts/bench.sh for startup and RSS"
        );
    }
    Ok(())
}

pub(super) fn cmd_bug_report(args: Vec<String>) -> Result<(), String> {
    let json = args.iter().any(|arg| arg == "--json");
    let mut title = None;
    let mut notes = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--title" => {
                i += 1;
                title = Some(args.get(i).ok_or("--title requires a value")?.as_str());
            }
            "--notes" => {
                i += 1;
                notes = Some(args.get(i).ok_or("--notes requires a value")?.as_str());
            }
            "--json" => {}
            other => return Err(format!("unknown bug-report flag `{other}`")),
        }
        i += 1;
    }
    let report = crate::posthog::build_bug_report(title, notes);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": true,
                "title": report.title,
                "markdown": report.markdown,
                "github_url": report.github_url,
            }))
            .map_err(|e| e.to_string())?
        );
    } else {
        println!("Title: {}\n", report.title);
        println!("{}\n", report.markdown);
        println!("Open in browser: {}", report.github_url);
    }
    Ok(())
}

pub(super) fn cmd_tree(_args: Vec<String>) -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let manager = WorktreeManager::open(&cwd).map_err(|error| error.to_string())?;
    println!("repository {}", manager.root().display());
    for worktree in manager.list().map_err(|error| error.to_string())? {
        println!(
            "{}  {}  {}",
            worktree.name,
            worktree.branch,
            worktree.path.display()
        );
    }
    Ok(())
}

pub(super) async fn cmd_doctor(args: Vec<String>) -> Result<(), String> {
    let redact = args.iter().any(|arg| arg == "--redact");
    if let Some(unknown) = args.iter().find(|arg| !matches!(arg.as_str(), "--redact")) {
        return Err(format!("unknown doctor flag `{unknown}`"));
    }
    let clean = |text: &str| {
        if redact {
            crate::posthog::scrub_text(text)
        } else {
            text.to_string()
        }
    };
    let clean_path = |path: &std::path::Path| {
        let normalized = fcode_protocol::normalize_display_path(&path.display().to_string());
        clean(&normalized)
    };
    let mut failures = 0;
    println!("fcode doctor{}", if redact { " (redacted)" } else { "" });
    let data = data_dir();
    match std::fs::create_dir_all(&data).and_then(|()| {
        let probe = data.join(".doctor");
        std::fs::write(&probe, b"ok")?;
        std::fs::remove_file(probe)
    }) {
        Ok(()) => println!("  ✓ data dir {}", clean_path(&data)),
        Err(error) => {
            failures += 1;
            println!(
                "  ✗ data dir {}: {}",
                clean_path(&data),
                clean(&error.to_string())
            );
        }
    }
    // Issue #114: when both the platform folder and the old default folder
    // hold a journal, fcode uses the platform folder and never merges them.
    // Name both folders and give the command that opens the other one.
    if let Some((used, other)) = fcode_protocol::paths::split_data_journals() {
        let open = if cfg!(windows) {
            format!(r#"$env:FCODE_DATA_DIR = "{}"; fcode"#, other.display())
        } else {
            format!("FCODE_DATA_DIR={} fcode", other.display())
        };
        println!(
            "  ! two journals: {} is in use and {} also holds one; open the other with `{open}` (fcode never merges or deletes journals)",
            clean_path(&used),
            clean_path(&other)
        );
    }
    // Issue #114: plugins or skills left in the old ~/.config/fcode folder
    // are not read and are never copied automatically; name the folder.
    if let Some(legacy) = fcode_protocol::paths::unshared_plugins_dir() {
        println!(
            "  ! plugins or skills in {} are not read; the config folder is {}",
            clean_path(&legacy),
            clean_path(&fcode_protocol::paths::config_dir())
        );
    }
    match ensure_daemon().await {
        Ok(api) => println!("  ✓ daemon {}", clean(&api.base)),
        Err(error) => {
            failures += 1;
            println!("  ✗ daemon: {}", clean(&error));
        }
    }
    match ProviderBackend::from_env() {
        Ok(provider) => {
            if let Err(error) = provider.refresh_local_providers().await {
                failures += 1;
                println!("  ✗ local provider probe: {}", clean(&error.to_string()));
            }
            let ready = provider.ready_providers();
            println!(
                "  {} credentials: {}",
                if ready.is_empty() { "!" } else { "✓" },
                if ready.is_empty() {
                    "none (run `/connect` in the TUI, `fcode providers connect <id>`, or set an API key env var)"
                        .to_string()
                } else {
                    ready.join(", ")
                }
            );
            if ready.is_empty() {
                failures += 1;
            }
        }
        Err(error) => {
            failures += 1;
            println!("  ✗ provider config: {}", clean(&error.to_string()));
        }
    }
    for name in ["fcode-daemon", "fcode-tui"] {
        let path = sibling(name);
        if path.exists() {
            println!("  ✓ {} {}", name, clean_path(&path));
        } else {
            println!("  ! {} not found next to fcode", name);
        }
    }
    if failures == 0 {
        println!("doctor: OK");
        Ok(())
    } else {
        Err(format!("doctor: {failures} check(s) failed"))
    }
}

pub(super) fn run_acp(mut args: Vec<String>) -> Result<(), String> {
    let mut protocol = fcode_acp::AcpProtocol::V1;
    let mut iter = args.drain(..);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--protocol" => {
                let value = iter.next().ok_or("--protocol requires 1 or 2")?;
                protocol = value.parse()?;
            }
            other => return Err(format!("unknown acp option `{other}`")),
        }
    }
    let data = data_dir();
    std::fs::create_dir_all(&data).map_err(|error| error.to_string())?;
    let backend = ProviderBackend::from_env().map_err(|error| error.to_string())?;
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    runtime
        .block_on(backend.refresh_local_providers())
        .map_err(|error| error.to_string())?;
    let model = std::env::var("FCODE_MODEL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| (!DEFAULT_MODEL.trim().is_empty()).then(|| DEFAULT_MODEL.to_string()))
        .or_else(|| local_first_ready_route(&backend))
        .ok_or_else(|| {
            "no model configured: set FCODE_MODEL, run `/connect` in the TUI, or run `fcode providers connect <id>`"
                .to_string()
        })?;
    let mcp = crate::McpSessionRegistry::new();
    let backend = backend.with_mcp(std::sync::Arc::clone(&mcp));
    let permissions = std::sync::Arc::new(crate::permission::PermissionRegistry::new());
    let plugins = std::sync::Arc::new(std::sync::RwLock::new(
        crate::plugins_api::discover_and_load_runtime(None),
    ));
    let dispatcher = WorkspaceDispatcher::new()
        .with_permissions(std::sync::Arc::clone(&permissions))
        .with_plugins(plugins)
        .with_mcp(std::sync::Arc::clone(&mcp));
    let approval_gate: std::sync::Arc<dyn fcode_core::ApprovalGate> =
        std::sync::Arc::new(crate::acp_executor::HeadlessApprovalGate::new(
            std::sync::Arc::clone(&permissions),
            Some(std::sync::Arc::clone(&mcp)),
        ));
    let engine = SessionEngine::open_with_parts(
        data.join("fcode-acp.sqlite3"),
        std::sync::Arc::new(backend),
        Some(std::sync::Arc::new(dispatcher)),
        Some(approval_gate),
    )
    .map_err(|error| error.to_string())?;
    let executor = runtime.block_on(async {
        std::sync::Arc::new(
            EngineAcpExecutor::new(engine, model)
                .with_mcp(mcp)
                .with_permissions(permissions),
        )
    });
    runtime
        .block_on(fcode_acp::serve_stdio(protocol, executor))
        .map_err(|error| error.to_string())
}

/// First ready `provider/model` chat route for standalone hosts (ACP) that
/// have no daemon to ask, mirroring the daemon catalog order: built-in
/// allowlist first, then custom providers.
fn local_first_ready_route(backend: &ProviderBackend) -> Option<String> {
    let ready = backend.ready_providers();
    if let Ok(catalog) = ProviderCatalog::builtin() {
        for entry in catalog.entries() {
            if !ready.iter().any(|id| id == entry.provider.as_str()) {
                continue;
            }
            if let Some(model) = entry
                .models
                .iter()
                .find(|model| model.capability == fcode_provider::ModelCapability::Chat)
            {
                return Some(format!("{}/{}", entry.provider.as_str(), model.model));
            }
        }
    }
    backend.custom_routes().into_iter().find(|route| {
        route
            .split_once('/')
            .is_some_and(|(name, _)| ready.iter().any(|id| id == name))
    })
}
