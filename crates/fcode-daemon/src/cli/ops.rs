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

/// The doctor's cleaning of a path for display: normalization first, then,
/// under `--redact`, the home placeholder and the report scrubber. Every
/// doctor line that carries a path goes through this one function.
fn doctor_path_text(path: &std::path::Path, redact: bool) -> String {
    let normalized = fcode_protocol::normalize_display_path(&path.display().to_string());
    if redact {
        redact_text_with_home(
            &normalized,
            fcode_protocol::paths::home_dir_env().as_deref(),
        )
    } else {
        normalized
    }
}

/// The doctor's redaction chain for any display text: first the home folder
/// becomes `<HOME>`, then the report scrubber runs. Path lines and the daemon
/// error text both use this chain so no line can leak the account name.
fn redact_text_with_home(text: &str, home: Option<&std::path::Path>) -> String {
    crate::posthog::scrub_text(&hide_home_prefix(text, home))
}

/// Replace every whole-path-segment occurrence of `home` (the resolver's
/// home folder, exactly as [`fcode_protocol::paths`] holds it (issue #114:
/// `HOME`, then `USERPROFILE`)) with the `<HOME>` placeholder. The scrubber
/// only recognises `/home/…`, `/Users/…` and `<drive>:\Users\…`, so a home
/// such as `/srv/people/alice` or `C:\Profiles\alice` would otherwise keep
/// the account name visible in a redacted report (review thread on #114).
/// A no-op when no home is known. Display-only: the result is never a path.
fn hide_home_prefix(text: &str, home: Option<&std::path::Path>) -> String {
    // A trailing separator in the variable would break the segment check
    // below (`Path::join` ignores it too), so compare without one. An empty
    // or bare-root home would match everywhere, so require a real folder.
    let Some(home) = home
        .map(|home| home.display().to_string())
        .map(|home| home.trim_end_matches(['/', '\\']).to_string())
        .filter(|home| home.len() >= 2)
    else {
        return text.to_string();
    };
    let bytes = text.as_bytes();
    let is_path_char = |byte: Option<&u8>| match byte {
        Some(byte) => {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'_' | b'-' | b'.' | b'~')
                || !byte.is_ascii()
        }
        None => false,
    };
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    while let Some(offset) = text[from..].find(home.as_str()) {
        let start = from + offset;
        let end = start + home.len();
        // Only whole path segments count: the home must not be flanked by a
        // character that continues a path segment, so `/srv/people/alice2`
        // and `/not/srv/people/alice` keep their segments while a path inside
        // a sentence such as `see /srv/people/alice/.local` is replaced.
        let whole_segment =
            !is_path_char(bytes.get(start.wrapping_sub(1))) && !is_path_char(bytes.get(end));
        if whole_segment {
            out.push_str(&text[from..start]);
            out.push_str("<HOME>");
            from = end;
        } else {
            // Advance one character at a time, on char boundaries (home can
            // start with a multi-byte character).
            let step = text[start..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&text[from..start + step]);
            from = start + step;
        }
    }
    out.push_str(&text[from..]);
    out
}

/// The doctor lines for a split journal pair (issue #114). No shell command
/// is printed: it breaks with paths containing spaces or `$`, and a running
/// daemon keeps the other folder open anyway, so the lines name both folders
/// and state the manual steps instead. Both folders go through the same
/// cleaning as every other doctor line.
fn doctor_split_journal_lines(
    used: &std::path::Path,
    other: &std::path::Path,
    redact: bool,
) -> Vec<String> {
    let used = doctor_path_text(used, redact);
    let other = doctor_path_text(other, redact);
    vec![
        format!(
            "  ! two journals: {used} is in use and {other} also holds one; fcode never merges or deletes journals"
        ),
        format!(
            "    to see the sessions of the other folder, end fcode and its daemon, set the environment variable FCODE_DATA_DIR to {other} and start fcode again"
        ),
    ]
}

pub(super) async fn cmd_doctor(args: Vec<String>) -> Result<(), String> {
    let redact = args.iter().any(|arg| arg == "--redact");
    if let Some(unknown) = args.iter().find(|arg| !matches!(arg.as_str(), "--redact")) {
        return Err(format!("unknown doctor flag `{unknown}`"));
    }
    let home = fcode_protocol::paths::home_dir_env();
    let clean = |text: &str| {
        if redact {
            redact_text_with_home(text, home.as_deref())
        } else {
            text.to_string()
        }
    };
    let clean_path = |path: &std::path::Path| doctor_path_text(path, redact);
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
    // Name both folders and state the manual steps; a printed command would
    // break with spaces and `$`, and a running daemon keeps the other folder
    // open, so none is printed.
    if let Some((used, other)) = fcode_protocol::paths::split_data_journals() {
        for line in doctor_split_journal_lines(&used, &other, redact) {
            println!("{line}");
        }
    }
    // Issue #114: plugins, skills, or a plugins.json file left in an old
    // profile-less config folder (the `~/.config/fcode` fallback, or
    // `%APPDATA%\fcode` on Windows dev and rc runs) are not read and are
    // never copied automatically; name each folder.
    for legacy in fcode_protocol::paths::unshared_plugins_dirs() {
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
    let mut setup = false;
    let mut iter = args.drain(..);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--protocol" => {
                let value = iter.next().ok_or("--protocol requires 1 or 2")?;
                protocol = value.parse()?;
            }
            "--setup" => setup = true,
            other => return Err(format!("unknown acp option `{other}`")),
        }
    }
    if setup && !providers::stdin_is_interactive() {
        return Err(
            "fcode acp --setup requires an interactive terminal; run `fcode providers connect <id>` (or `fcode providers connect <id> --key-env <ENV>`) and restart the ACP client"
                .to_string(),
        );
    }
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    if setup {
        return runtime.block_on(providers::cmd_provider_setup());
    }
    let data = data_dir();
    std::fs::create_dir_all(&data).map_err(|error| error.to_string())?;
    let backend = ProviderBackend::from_env().map_err(|error| error.to_string())?;
    runtime
        .block_on(backend.refresh_local_providers())
        .map_err(|error| error.to_string())?;
    let model = std::env::var("FCODE_MODEL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| (!DEFAULT_MODEL.trim().is_empty()).then(|| DEFAULT_MODEL.to_string()))
        .or_else(|| local_first_ready_route(&backend));
    let executor: std::sync::Arc<dyn fcode_acp::PromptExecutor> = if let Some(model) = model {
        let mcp = crate::McpSessionRegistry::new();
        let backend = backend.with_mcp(std::sync::Arc::clone(&mcp));
        let permissions = std::sync::Arc::new(crate::permission::PermissionRegistry::new());
        let plugins = std::sync::Arc::new(std::sync::RwLock::new(
            crate::plugins_api::discover_and_load_runtime(),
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
        let environments = std::sync::Arc::new(crate::environments::EnvironmentRegistry::new());
        let engine_for_check = engine.clone();
        let env_for_check = std::sync::Arc::clone(&environments);
        runtime.block_on(async {
            std::sync::Arc::new(
                EngineAcpExecutor::new(engine, model)
                    .with_mcp(mcp)
                    .with_permissions(permissions)
                    .with_prompt_admission(std::sync::Arc::new(move |session_id| {
                        if engine_for_check.session_is_remote(session_id)
                            && env_for_check.explicit_for_session(session_id).is_none()
                        {
                            return Err(fcode_core::CoreError::EnvironmentRebindRequired(
                                session_id,
                            ));
                        }
                        Ok(())
                    })),
            )
        })
    } else {
        eprintln!(
            "fcode acp: no usable model configured; prompts return AUTH_REQUIRED until `fcode acp --setup` connects a provider"
        );
        std::sync::Arc::new(fcode_acp::UnconfiguredExecutor)
    };
    runtime
        .block_on(fcode_acp::serve_stdio(protocol, executor))
        .map_err(|error| error.to_string())
}

/// First ready `provider/model` chat route for standalone hosts (ACP) that
/// have no daemon to ask, mirroring the daemon catalog order: built-in
/// allowlist first, then custom providers.
fn local_first_ready_route(backend: &ProviderBackend) -> Option<String> {
    let ready = backend.ready_providers();
    let routes = backend.custom_routes();
    select_first_ready_route(&ready, &routes)
}

fn select_first_ready_route(ready: &[String], routes: &[String]) -> Option<String> {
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
    routes.iter().find_map(|route| {
        route
            .split_once('/')
            .filter(|(name, _)| ready.iter().any(|id| id == name))
            .map(|_| route.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OfflineTransport;

    #[async_trait::async_trait]
    impl fcode_provider::HttpTransport for OfflineTransport {
        async fn send(
            &self,
            _request: fcode_provider::HttpRequest,
        ) -> Result<fcode_provider::HttpResponse, fcode_provider::ProviderError> {
            Err(fcode_provider::ProviderError::Transport(
                "offline test transport".to_string(),
            ))
        }
    }

    #[test]
    fn local_keyless_model_is_a_usable_acp_route() {
        let mut backend = ProviderBackend::new(std::sync::Arc::new(OfflineTransport));
        backend
            .with_custom_endpoint(
                "lmstudio",
                "http://127.0.0.1:1234/v1",
                None,
                fcode_provider::WireKind::OpenAiChat,
                vec!["local-model".to_string()],
                Vec::new(),
            )
            .expect("local provider");
        assert_eq!(
            select_first_ready_route(&["lmstudio".to_string()], &backend.custom_routes())
                .as_deref(),
            Some("lmstudio/local-model")
        );
    }

    #[test]
    fn keyed_builtin_provider_is_selected_without_custom_routes() {
        let catalog = ProviderCatalog::builtin().expect("builtin catalog");
        let expected = catalog
            .entries()
            .iter()
            .find(|entry| entry.provider.as_str() == "vultr")
            .and_then(|entry| {
                entry
                    .models
                    .iter()
                    .find(|model| model.capability == fcode_provider::ModelCapability::Chat)
            })
            .map(|model| format!("vultr/{}", model.model))
            .expect("builtin vultr chat model");
        // A built-in provider whose env key counts as configured must select
        // its catalog chat route even when no custom route exists.
        let backend = ProviderBackend::new(std::sync::Arc::new(OfflineTransport))
            .with_key("VULTR_INFERENCE_API_KEY", "test-key");
        assert_eq!(
            local_first_ready_route(&backend).as_deref(),
            Some(expected.as_str())
        );
    }

    fn split_lines(redact: bool) -> String {
        doctor_split_journal_lines(
            std::path::Path::new("/home/user/.local/share/fcode"),
            std::path::Path::new("/home/user/My Documents/fcode"),
            redact,
        )
        .join("\n")
    }

    #[test]
    fn doctor_split_journal_lines_name_both_folders_and_print_no_command() {
        let text = split_lines(false);
        assert!(text.contains("/home/user/.local/share/fcode"), "{text}");
        assert!(text.contains("/home/user/My Documents/fcode"), "{text}");
        assert!(text.contains("end fcode and its daemon"), "{text}");
        assert!(
            !text.contains("FCODE_DATA_DIR="),
            "no shell command: {text}"
        );
        assert!(!text.contains('$'), "no shell syntax: {text}");
    }

    #[test]
    fn redacted_doctor_paths_hide_a_non_standard_home() {
        // The scrubber only knows `/home/…`, `/Users/…` and
        // `<drive>:\Users\…`; a home outside those rules must still leave
        // no account name behind (review thread on #114).
        let home = std::path::Path::new("/srv/people/alice");
        assert_eq!(
            redact_text_with_home("/srv/people/alice/.local/share/fcode", Some(home)),
            "<HOME>/.local/share/fcode"
        );
        assert_eq!(
            redact_text_with_home(
                r"C:\Profiles\alice\AppData\Local\fcode",
                Some(std::path::Path::new(r"C:\Profiles\alice"))
            ),
            r"<HOME>\AppData\Local\fcode"
        );
        // A similar folder whose name only starts like the home keeps its
        // segments, and a path without a known home reaches the scrubber
        // unchanged.
        assert_eq!(
            redact_text_with_home("/srv/people/alice2/fcode", Some(home)),
            "/srv/people/alice2/fcode"
        );
        assert_eq!(
            redact_text_with_home("/srv/people/alice/fcode", None),
            "/srv/people/alice/fcode"
        );
        // Sentence text from the daemon timeout error names daemon.log under
        // the data folder, so the home is not at a text edge.
        assert_eq!(
            redact_text_with_home(
                "daemon did not become healthy; see /srv/people/alice/.local/share/fcode/daemon.log",
                Some(home)
            ),
            "daemon did not become healthy; see <HOME>/.local/share/fcode/daemon.log"
        );
        assert_eq!(
            redact_text_with_home(
                r"daemon did not become healthy; see C:\Profiles\alice\AppData\Local\fcode\daemon.log",
                Some(std::path::Path::new(r"C:\Profiles\alice"))
            ),
            r"daemon did not become healthy; see <HOME>\AppData\Local\fcode\daemon.log"
        );
    }

    #[test]
    fn doctor_path_text_hides_the_resolver_home_of_this_process() {
        // The production wiring: `doctor_path_text` reads the resolver's own
        // home, so every doctor path under it loses the account name.
        let Some(home) = fcode_protocol::paths::home_dir_env() else {
            return; // No home known on this host: nothing to hide.
        };
        let home_text = home.display().to_string();
        if home_text.len() < 2 {
            return; // A bare root holds no account name to hide.
        }
        let text = doctor_path_text(&home.join(".local").join("share").join("fcode"), true);
        assert!(!text.contains(&home_text), "home leaked: {text}");
        assert!(
            text.contains("<HOME>") || text.contains("<USER>"),
            "no placeholder: {text}"
        );
    }

    #[test]
    fn doctor_split_journal_lines_with_redact_leave_no_home_path() {
        let text = split_lines(true);
        assert!(!text.contains("/home/user"), "home path leaked: {text}");
        assert!(
            text.contains("<HOME>") || text.contains("<USER>"),
            "redaction placeholder missing: {text}"
        );
        assert!(
            text.contains("FCODE_DATA_DIR"),
            "the environment variable must still be named: {text}"
        );
    }
}
