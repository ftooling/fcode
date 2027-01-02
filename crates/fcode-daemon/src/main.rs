// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! `fcode-daemon` entry point.

use std::path::PathBuf;

use fcode_core::SessionEngine;
use fcode_daemon::{DaemonState, ProviderBackend, WorkspaceDispatcher, http, ipc};
use tokio_util::sync::CancellationToken;

const HELP: &str = "\
fcode-daemon: native fcode session daemon

USAGE:
    fcode-daemon [OPTIONS]

OPTIONS:
    --db <PATH>       SQLite journal (default: ./fcode.sqlite3)
    --socket <PATH>   UDS/Named Pipe path
    --http <ADDR>     HTTP bind address (default: 127.0.0.1:<profile port>)
    --max-steps <N>   Default agent step budget per turn (4..512)
    --profile <NAME>  Runtime profile: dev, rc, or stable
    --version         Print the version and exit
    -h, --help        Print this help and exit
";

struct Options {
    db: PathBuf,
    socket: PathBuf,
    http: String,
    max_steps: Option<usize>,
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut raw = std::env::args().skip(1).collect::<Vec<_>>();
    if let Some(profile) = fcode_protocol::profile::take_profile_flag(&mut raw)? {
        fcode_protocol::profile::set_active_profile(profile);
    }
    let mut args = raw.into_iter();
    let mut db = PathBuf::from("fcode.sqlite3");
    let mut socket = ipc::default_socket_path();
    let mut http_addr = format!("127.0.0.1:{}", fcode_protocol::profile::http_port());
    let mut max_steps = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => db = PathBuf::from(args.next().ok_or("--db requires a path")?),
            "--socket" => socket = PathBuf::from(args.next().ok_or("--socket requires a path")?),
            "--http" => http_addr = args.next().ok_or("--http requires an address")?,
            "--profile" => {
                // Already consumed by `take_profile_flag`; keep a clear error
                // if a caller bypasses the pre-scan.
                return Err("--profile is parsed before other flags".to_string());
            }
            "--max-steps" => {
                max_steps = Some(
                    args.next()
                        .ok_or("--max-steps requires a number")?
                        .parse::<usize>()
                        .map_err(|_| "--max-steps must be a number")?,
                );
            }
            "--version" => {
                println!(
                    "fcode-daemon {} (commit {})",
                    fcode_protocol::PROTOCOL_VERSION,
                    fcode_protocol::BUILD_COMMIT
                );
                return Ok(None);
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            other => return Err(format!("unknown argument `{other}`; try --help")),
        }
    }
    Ok(Some(Options {
        db,
        socket,
        http: http_addr,
        max_steps,
    }))
}

fn http_host_is_loopback(addr: &str) -> bool {
    let host = if let Some(rest) = addr.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else if let Some((host, port)) = addr.rsplit_once(':') {
        if port.bytes().all(|byte| byte.is_ascii_digit()) {
            host
        } else {
            addr
        }
    } else {
        addr
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

fn remote_mode_enabled(allow_remote: bool, token: Option<&str>) -> bool {
    allow_remote && token.map(str::trim).is_some_and(|token| !token.is_empty())
}

fn validate_http_bind(addr: &str, allow_remote: bool, token: Option<&str>) -> Result<(), String> {
    if http_host_is_loopback(addr) {
        return Ok(());
    }
    if !allow_remote {
        return Err(format!(
            "refusing non-loopback HTTP bind `{addr}`; set FCODE_ALLOW_REMOTE_API=1 and FCODE_API_TOKEN to opt in"
        ));
    }
    if token.map(str::trim).is_none_or(str::is_empty) {
        return Err(format!(
            "non-loopback HTTP bind `{addr}` requires FCODE_API_TOKEN"
        ));
    }
    Ok(())
}

/// True when both paths name the same entry: their canonical forms are equal
/// when both can be computed (so a relative `--db fcode.sqlite3` resolves to
/// the working folder's journal), falling back to lexical equality while
/// either path is missing or cannot be canonicalized.
fn same_physical_path(left: &std::path::Path, right: &std::path::Path) -> bool {
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// True when `db` is the journal file of `folder`, the path the CLI launcher
/// of `ensure_daemon` passes when it starts the daemon on the resolver's
/// data folder. Another `--db` selects a journal in neither default folder
/// (issue #114 review thread: the split-journal notice may not name a folder
/// this daemon does not open).
fn opens_journal_of(db: &std::path::Path, folder: &std::path::Path) -> bool {
    same_physical_path(db, &folder.join(fcode_protocol::paths::JOURNAL_FILE))
}

async fn run(options: Options) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let allow_remote = std::env::var("FCODE_ALLOW_REMOTE_API").is_ok_and(|value| value == "1");
    let api_token = std::env::var("FCODE_API_TOKEN").ok();
    let remote_mode = remote_mode_enabled(allow_remote, api_token.as_deref());
    validate_http_bind(&options.http, allow_remote, api_token.as_deref())?;
    // Issue #114: the platform data folder and the old default
    // ~/.local/share folder can each hold a journal. The platform folder is
    // used and journals are never moved or merged; note this once on stderr
    // like the other start messages (the daemon binary installs no log
    // subscriber, so tracing would go nowhere) and let `fcode doctor` name
    // both folders. The notice names the platform folder as in use, so it is
    // printed only when this daemon opens that folder's journal: with
    // another `--db` the daemon opens a journal in neither folder and must
    // not claim either is active (review thread on #114).
    if let Some((used, other)) = fcode_protocol::paths::split_data_journals()
        && opens_journal_of(&options.db, &used)
    {
        eprintln!(
            "fcode-daemon: two data journals: using {}, {} also holds one and is never merged (see `fcode doctor`)",
            used.display(),
            other.display()
        );
    }
    let mcp = fcode_daemon::McpSessionRegistry::new();
    let backend =
        std::sync::Arc::new(ProviderBackend::from_env()?.with_mcp(std::sync::Arc::clone(&mcp)));
    if let Err(error) = backend.refresh_local_providers().await {
        tracing::warn!(%error, "local provider discovery failed");
    }
    let provider_catalog = (*backend).clone();
    let pools = std::sync::Arc::new(provider_catalog.pools());
    let plugins = std::sync::Arc::new(std::sync::RwLock::new(
        fcode_daemon::plugins_api::discover_and_load_runtime(),
    ));
    let telemetry_path = options.db.with_file_name("telemetry.sqlite3");
    if let Some(parent) = telemetry_path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    let telemetry = std::sync::Arc::new(std::sync::Mutex::new(fcode_memory::TelemetryStore::open(
        &telemetry_path,
    )?));
    let read_only = fcode_daemon::read_only::ReadOnlyRegistry::new();
    let checkpoints =
        std::sync::Arc::new(fcode_daemon::checkpoints::CheckpointStore::default_store());
    let permissions = std::sync::Arc::new(fcode_daemon::permission::PermissionRegistry::new());
    let approvals = fcode_daemon::approval::ApprovalBroker::new();
    let environments = std::sync::Arc::new(fcode_daemon::environments::EnvironmentRegistry::new());
    let approval_gate = std::sync::Arc::new(
        fcode_daemon::approval::DaemonApprovalGate::new(
            std::sync::Arc::clone(&approvals),
            std::sync::Arc::clone(&permissions),
        )
        .with_mcp(std::sync::Arc::clone(&mcp)),
    );
    let workspace_locks =
        std::sync::Arc::new(fcode_daemon::workspace_lock::WorkspaceLockRegistry::new());
    let active_repos = std::sync::Arc::new(fcode_daemon::active_repo::ActiveRepoRegistry::new());
    let file_hashes = std::sync::Arc::new(fcode_daemon::dispatcher::ReadFileHashes::new());
    let dispatcher = std::sync::Arc::new(
        WorkspaceDispatcher::new()
            .with_read_only(read_only.clone())
            .with_checkpoints(std::sync::Arc::clone(&checkpoints))
            .with_file_hashes(std::sync::Arc::clone(&file_hashes))
            .with_permissions(std::sync::Arc::clone(&permissions))
            .with_plugins(std::sync::Arc::clone(&plugins))
            .with_environments(std::sync::Arc::clone(&environments))
            .with_mcp(std::sync::Arc::clone(&mcp))
            .with_workspace_locks(std::sync::Arc::clone(&workspace_locks))
            .with_active_repos(std::sync::Arc::clone(&active_repos)),
    );
    let engine_db = options.db.clone();
    let engine = tokio::task::spawn_blocking(move || {
        SessionEngine::open_with_parts(&engine_db, backend, Some(dispatcher), Some(approval_gate))
    })
    .await??;
    if let Some(max_steps) = options.max_steps {
        engine.set_max_agent_steps(max_steps);
    } else if std::env::var(fcode_core::MAX_AGENT_STEPS_ENV).is_err()
        && let Ok(settings) = fcode_provider::config_store::load_settings()
    {
        engine.set_max_agent_steps(settings.max_agent_steps as usize);
    }
    let scheduler = fcode_daemon::schedule::spawn_loop(
        engine.clone(),
        Some(std::sync::Arc::clone(&permissions)),
    );
    let state = DaemonState::new(engine)
        .with_provider(provider_catalog)
        .with_pools(pools)
        .with_plugins(plugins)
        .with_telemetry(telemetry)
        .with_read_only(read_only)
        .with_checkpoints(checkpoints)
        .with_read_file_hashes(file_hashes)
        .with_permissions(permissions)
        .with_approvals(approvals)
        .with_environments(environments)
        .with_mcp(mcp)
        .with_workspace_locks(workspace_locks)
        .with_active_repos(active_repos);
    let shutdown = CancellationToken::new();
    let updater_token = uuid::Uuid::new_v4().simple().to_string();
    let token_path = fcode_daemon::schedule::data_dir().join("updater.token");
    if let Some(parent) = token_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&token_path, &updater_token).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&token_path, std::fs::Permissions::from_mode(0o600));
        }
    }
    let state = state
        .with_updater_token(updater_token)
        .with_shutdown(shutdown.clone());
    if remote_mode {
        state
            .load_remote_persistent_state()
            .map_err(|error| format!("failed to load remote device state: {error}"))?;
    }
    let forced = CancellationToken::new();

    let ipc_state = state.clone();
    let ipc_socket = options.socket.clone();
    let ipc_shutdown = shutdown.clone();
    let ipc_forced = forced.clone();
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let mut ipc_task = tokio::spawn(async move {
        ipc::serve_listener(
            &ipc_socket,
            ipc_state,
            ipc_shutdown,
            ipc_forced,
            Some(ready_tx),
        )
        .await
    });
    match tokio::time::timeout(std::time::Duration::from_secs(5), ready_rx).await {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(error))) => return Err(error.into()),
        Ok(Err(error)) => {
            return Err(format!("ipc listener did not start: {error}").into());
        }
        Err(_) => return Err("ipc listener startup timed out".into()),
    }

    let listener = tokio::net::TcpListener::bind(&options.http).await?;
    // Only the daemon that owns both the IPC listener and the HTTP port
    // writes the pid file, so a loser of a concurrent start cannot overwrite
    // the running daemon's pid with its own.
    let pid_path = options.db.with_file_name("daemon.pid");
    if let Err(error) = std::fs::write(&pid_path, std::process::id().to_string()) {
        eprintln!(
            "fcode-daemon: cannot write pid file {}: {error}",
            pid_path.display()
        );
    }
    let address = listener.local_addr()?;
    eprintln!(
        "fcode-daemon {} ready: http={address} ipc={}",
        fcode_protocol::PROTOCOL_VERSION,
        options.socket.display()
    );
    if fcode_daemon::posthog::is_egress_allowed_from_env(
        &fcode_provider::config_store::load_settings().unwrap_or_default(),
    ) {
        tokio::spawn(fcode_daemon::posthog::capture_event(
            "app_started",
            "daemon",
            serde_json::json!({ "app_mode": "daemon" }),
        ));
    }
    let http_state = state.clone();
    let http_shutdown = shutdown.clone();
    let server = axum::serve(listener, http::router(std::sync::Arc::new(http_state)))
        .with_graceful_shutdown(async move { http_shutdown.cancelled().await });
    let mut server = Box::pin(std::future::IntoFuture::into_future(server));

    let mut ipc_done = false;
    let mut server_done = false;
    tokio::select! {
        result = &mut server => {
            server_done = true;
            if let Err(error) = result {
                eprintln!("fcode-daemon: http server failed: {error}");
            }
        }
        result = &mut ipc_task => {
            ipc_done = true;
            if !shutdown.is_cancelled() {
                let message = match result {
                    Ok(Ok(())) => "ipc listener stopped unexpectedly".to_string(),
                    Ok(Err(error)) => format!("ipc listener failed: {error}"),
                    Err(error) => format!("ipc listener task failed: {error}"),
                };
                return Err(message.into());
            }
        }
        _ = tokio::signal::ctrl_c() => {}
        () = forced.cancelled() => {}
    }
    shutdown.cancel();
    scheduler.abort();
    if !forced.is_cancelled() {
        if !server_done {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), &mut server).await;
        }
        if !ipc_done {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), &mut ipc_task).await;
        }
    } else if !ipc_done {
        // Forced shutdown skips the HTTP drain but still lets the listener
        // remove its socket before the runtime exits.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), &mut ipc_task).await;
    }
    Ok(())
}

fn sandbox_exec(args: Vec<std::ffi::OsString>) -> std::process::ExitCode {
    // Argument collection stays in OsString end to end: managed worktree
    // calls pass repository paths through the helper verbatim, and those
    // bytes are only guaranteed to be valid on the host filesystem, not
    // UTF-8 (a Latin-1 file name is legal on Linux).
    let mut args = args.into_iter();
    let mut workspace = None;
    let mut extra_writable = Vec::new();
    let mut extra_read_only = Vec::new();
    let mut allow_network = true;
    let mut quiet = false;
    let mut program = None;
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy().into_owned();
        if arg == "--" {
            program = args.next();
            break;
        } else if arg == "--no-network" {
            allow_network = false;
        } else if arg == "--quiet" {
            // Lifecycle hooks capture stderr for their own error reporting,
            // so the startup diagnostic must not pollute it.
            quiet = true;
        } else if arg == "--rw" {
            let Some(path) = args.next() else {
                eprintln!("fcode-daemon sandbox-exec: --rw requires a path");
                return std::process::ExitCode::from(126);
            };
            extra_writable.push(std::path::PathBuf::from(path));
        } else if let Some(rest) = text.strip_prefix("--rw=") {
            extra_writable.push(std::path::PathBuf::from(rest));
        } else if arg == "--ro" {
            let Some(path) = args.next() else {
                eprintln!("fcode-daemon sandbox-exec: --ro requires a path");
                return std::process::ExitCode::from(126);
            };
            extra_read_only.push(std::path::PathBuf::from(path));
        } else if let Some(rest) = text.strip_prefix("--ro=") {
            extra_read_only.push(std::path::PathBuf::from(rest));
        } else if text.starts_with("--") {
            eprintln!("fcode-daemon sandbox-exec: unknown option `{text}`");
            return std::process::ExitCode::from(126);
        } else {
            if workspace.is_some() {
                eprintln!("fcode-daemon sandbox-exec: expected `--` before the program");
                return std::process::ExitCode::from(126);
            }
            workspace = Some(arg);
        }
    }
    let Some(workspace) = workspace else {
        eprintln!("fcode-daemon sandbox-exec: workspace is required");
        return std::process::ExitCode::from(126);
    };
    let Some(program) = program else {
        eprintln!("fcode-daemon sandbox-exec: program is required");
        return std::process::ExitCode::from(126);
    };
    let program_args: Vec<std::ffi::OsString> = args.collect();
    let mut policy = fcode_tools::SandboxPolicy::workspace(&workspace);
    policy.extra_writable = extra_writable;
    policy.read_only.extend(extra_read_only);
    policy.allow_network = allow_network;

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        match fcode_tools::sandbox::apply(&policy) {
            Ok(kind) => {
                if !quiet {
                    eprintln!("fcode sandbox: {kind:?}");
                }
            }
            Err(error) => {
                eprintln!("fcode-daemon sandbox-exec: {error}");
                return std::process::ExitCode::from(126);
            }
        }
        let error = std::process::Command::new(&program)
            .args(&program_args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .exec();
        eprintln!("fcode-daemon sandbox-exec: exec failed: {error}");
        std::process::ExitCode::from(126)
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::CommandExt;
        // APFS stores names as valid UTF-8, so the lossy conversion is exact
        // on this platform.
        let program = program.to_string_lossy().into_owned();
        let program_args: Vec<String> = program_args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let mut command =
            match fcode_tools::sandbox::seatbelt_command(&policy, &program, &program_args) {
                Ok(command) => command,
                Err(error) => {
                    eprintln!("fcode-daemon sandbox-exec: {error}");
                    return std::process::ExitCode::from(126);
                }
            };
        if !quiet {
            eprintln!("fcode sandbox: Seatbelt");
        }
        let error = command
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .exec();
        eprintln!("fcode-daemon sandbox-exec: exec failed: {error}");
        std::process::ExitCode::from(126)
    }
    #[cfg(target_os = "windows")]
    {
        let cwd = match std::env::current_dir() {
            Ok(cwd) => cwd,
            Err(error) => {
                eprintln!("fcode-daemon sandbox-exec: cannot read cwd: {error}");
                return std::process::ExitCode::from(126);
            }
        };
        // Windows argv is UTF-16; the OS already round-trips every path the
        // managed calls pass, so the lossy conversion cannot mangle them here.
        let program = program.to_string_lossy().into_owned();
        let program_args: Vec<String> = program_args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        match fcode_tools::sandbox::run_windows_sandboxed(
            &policy,
            &program,
            &program_args,
            &cwd,
            &[],
        ) {
            Ok(code) => {
                if !quiet {
                    eprintln!("fcode sandbox: AppContainer");
                }
                std::process::exit(code);
            }
            Err(error) => {
                eprintln!("fcode-daemon sandbox-exec: {error}");
                std::process::ExitCode::from(126)
            }
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (policy, program, program_args);
        eprintln!("fcode-daemon sandbox-exec: unsupported host");
        std::process::ExitCode::from(126)
    }
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let raw = std::env::args_os().skip(1).collect::<Vec<_>>();
    if raw.first().is_some_and(|arg| arg == "sandbox-exec") {
        return sandbox_exec(raw.into_iter().skip(1).collect());
    }
    let options = match parse_args() {
        Ok(Some(options)) => options,
        Ok(None) => return std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("fcode-daemon: {message}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match run(options).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fcode-daemon: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_split_journal_notice_only_names_the_journal_this_daemon_opens() {
        let folder = std::path::Path::new("/home/user/.local/share/fcode");
        // The launcher's `--db <data>/fcode.sqlite3`: the notice may speak.
        assert!(opens_journal_of(
            &folder.join(fcode_protocol::paths::JOURNAL_FILE),
            folder
        ));
        // An explicit other `--db`: the daemon opens neither default
        // folder's journal and must not claim either is in use.
        assert!(!opens_journal_of(
            std::path::Path::new("/srv/chosen/custom.sqlite3"),
            folder
        ));
        // A relative name outside that folder and a different file name
        // open nothing here.
        assert!(!opens_journal_of(
            std::path::Path::new("fcode.sqlite3"),
            folder
        ));
        assert!(!opens_journal_of(&folder.join("telemetry.sqlite3"), folder));
    }

    #[test]
    fn the_split_journal_notice_accepts_a_relative_db_in_the_preferred_folder() {
        let root = tempfile::tempdir().expect("tempdir");
        let folder = root.path().join("fcode");
        std::fs::create_dir_all(&folder).expect("create folder");
        std::fs::write(folder.join(fcode_protocol::paths::JOURNAL_FILE), b"journal")
            .expect("write journal");
        let original = std::env::current_dir().expect("current dir");
        std::env::set_current_dir(&folder).expect("enter folder");
        let opened = opens_journal_of(
            std::path::Path::new(fcode_protocol::paths::JOURNAL_FILE),
            &folder,
        );
        std::env::set_current_dir(&original).expect("restore current dir");
        assert!(opened);
    }

    #[test]
    fn remote_mode_requires_flag_and_non_empty_token() {
        assert!(!remote_mode_enabled(false, Some("secret")));
        assert!(!remote_mode_enabled(true, None));
        assert!(!remote_mode_enabled(true, Some("  ")));
        assert!(remote_mode_enabled(true, Some("secret")));
    }

    #[test]
    fn non_loopback_bind_requires_explicit_opt_in_and_token() {
        assert!(validate_http_bind("127.0.0.1:8899", false, None).is_ok());
        assert!(validate_http_bind("[::1]:8899", false, None).is_ok());
        assert!(validate_http_bind("0.0.0.0:8899", false, None).is_err());
        assert!(validate_http_bind("0.0.0.0:8899", true, None).is_err());
        assert!(validate_http_bind("0.0.0.0:8899", true, Some("  ")).is_err());
        assert!(validate_http_bind("0.0.0.0:8899", true, Some("secret")).is_ok());
    }
}
