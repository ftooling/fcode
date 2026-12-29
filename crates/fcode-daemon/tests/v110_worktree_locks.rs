// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! v1.1.0 integration tests: canonical repository locks, worktree isolation,
//! human-approved patch review, safe teardown, and WAL crash integrity.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
// Used only by the non-Windows crash-recovery test below.
#[cfg(not(windows))]
use fcode_memory::MemoryStore;
#[cfg(not(windows))]
use fcode_protocol::SessionId;
use serde_json::{Value, json};
// Used only by the non-Windows crash-recovery test below.
#[cfg(not(windows))]
use std::str::FromStr;

type Capture = Arc<Mutex<Vec<Value>>>;

fn json_response(body: Value) -> Response {
    (StatusCode::OK, Json(body)).into_response()
}

async fn fake_llm_handler(State(requests): State<Capture>, Json(body): Json<Value>) -> Response {
    requests.lock().expect("llm requests").push(body.clone());
    let has_tool_result = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|message| message["role"] == "tool");
    let last_user = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find(|message| message["role"] == "user")
        .and_then(|message| message["content"].as_str())
        .unwrap_or("")
        .to_string();
    if !has_tool_result && last_user.contains("git-lock") {
        return json_response(json!({
            "id": "chatcmpl-git",
            "model": "model-x",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_git_lock",
                        "type": "function",
                        "function": {
                            "name": "run_command",
                            "arguments": "{\"program\":\"git\",\"args\":[\"commit\",\"--allow-empty\",\"-m\",\"hold\"]}"
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        }));
    }
    if !has_tool_result && last_user.contains("write-shared") {
        return json_response(json!({
            "id": "chatcmpl-write",
            "model": "model-x",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_write_shared",
                        "type": "function",
                        "function": {
                            "name": "write_file",
                            "arguments": "{\"path\":\"shared.txt\",\"content\":\"from session b\"}"
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        }));
    }
    json_response(json!({
        "id": "chatcmpl-final",
        "model": "model-x",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "final answer"},
            "finish_reason": "stop"
        }]
    }))
}

async fn spawn_fake_llm() -> String {
    let requests: Capture = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/v1/chat/completions", post(fake_llm_handler))
        .with_state(requests);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind llm");
    let addr = listener.local_addr().expect("llm addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

async fn http_json(
    client: &reqwest::Client,
    method: &str,
    url: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = client.request(
        reqwest::Method::from_bytes(method.as_bytes()).expect("method"),
        url,
    );
    if let Some(body) = body {
        builder = builder.json(&body);
    }
    let response = match builder.send().await {
        Ok(response) => response,
        Err(error) => panic!(
            "request failed: {error}\ndaemon log tail:\n{}",
            daemon_log_tail(60)
        ),
    };
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("probe port");
    listener.local_addr().expect("addr").port()
}

fn git(cwd: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .env("GIT_AUTHOR_NAME", "fcode")
        .env("GIT_AUTHOR_EMAIL", "fcode@example.test")
        .env("GIT_COMMITTER_NAME", "fcode")
        .env("GIT_COMMITTER_EMAIL", "fcode@example.test")
        .stdin(Stdio::null())
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repo(repo: &Path) {
    std::fs::create_dir_all(repo).expect("repo dir");
    git(repo, &["init", "-q"]);
    git(repo, &["config", "user.email", "fcode@example.test"]);
    git(repo, &["config", "user.name", "fcode"]);
    std::fs::write(repo.join("README.md"), "seed\n").expect("seed");
    git(repo, &["add", "README.md"]);
    git(repo, &["commit", "-q", "-m", "initial"]);
}

/// Log file of the daemon whose request failed, so a transport-level
/// failure carries the daemon-side diagnostics (slow-launch reports
/// included) into the CI log instead of dying as a bare reqwest error.
static DAEMON_LOG: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

fn daemon_log_tail(lines: usize) -> String {
    let path = DAEMON_LOG.lock().expect("log guard").clone();
    let Some(path) = path else {
        return "no daemon log registered".to_string();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return format!("{}: unreadable", path.display());
    };
    text.lines().rev().take(lines).collect::<Vec<_>>().join(
        "
",
    )
}

struct DaemonProcess {
    child: Child,
    base: String,
    data_dir: PathBuf,
    // Read only by `restart`, which the crash-recovery test (non-Windows) uses.
    #[cfg(not(windows))]
    config_dir: PathBuf,
}

impl DaemonProcess {
    fn spawn(root: &Path, llm_url: &str) -> Self {
        let data_dir = root.join("data");
        let config_dir = root.join("config");
        std::fs::create_dir_all(data_dir.join("ipc")).expect("data");
        std::fs::create_dir_all(config_dir.join("plugins")).expect("config");
        std::fs::write(
            config_dir.join("providers.toml"),
            format!(
                "[providers.mock]\nbase_url = \"{llm_url}/v1\"\nwire = \"openai\"\nchat_models = [\"model-x\"]\ndefault_model = \"model-x\"\n"
            ),
        )
        .expect("providers.toml");
        let port = free_port();
        let base = format!("http://127.0.0.1:{port}");
        let child = spawn_daemon_process(&data_dir, &config_dir, port);
        *DAEMON_LOG.lock().expect("log guard") = Some(data_dir.join("daemon.err"));
        Self {
            child,
            base,
            data_dir,
            #[cfg(not(windows))]
            config_dir,
        }
    }

    #[cfg(not(windows))]
    fn restart(&mut self) {
        let port = free_port();
        self.base = format!("http://127.0.0.1:{port}");
        self.child = spawn_daemon_process(&self.data_dir, &self.config_dir, port);
    }

    // Used only by the crash-recovery test (non-Windows).
    #[cfg(not(windows))]
    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    #[cfg(not(windows))]
    fn db_path(&self) -> PathBuf {
        self.data_dir.join("fcode.sqlite3")
    }

    #[cfg(not(windows))]
    fn lock_dir(&self) -> PathBuf {
        self.data_dir.join("workspace-locks")
    }

    /// Poll `/healthz` and fail with the daemon exit status and captured output
    /// so startup failures never appear as an unexplained timeout.
    async fn wait_health(&mut self, client: &reqwest::Client, phase: &str) {
        let output_path = self.data_dir.join("daemon.err");
        for _ in 0..300 {
            if let Some(status) = self
                .child
                .try_wait()
                .unwrap_or_else(|error| panic!("daemon wait failed: {error}"))
            {
                panic!(
                    "{phase}: daemon exited with {status} before becoming healthy at {}\n--- captured daemon output ---\n{}",
                    self.base,
                    std::fs::read_to_string(&output_path).unwrap_or_default()
                );
            }
            if let Ok(response) = client.get(format!("{}/healthz", self.base)).send().await
                && response.status().is_success()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!(
            "{phase}: daemon did not become healthy at {}\n--- captured daemon output ---\n{}",
            self.base,
            std::fs::read_to_string(&output_path).unwrap_or_default()
        );
    }
}

impl Drop for DaemonProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_daemon_process(data_dir: &Path, config_dir: &Path, port: u16) -> Child {
    let bin_dir = PathBuf::from(env!("CARGO_BIN_EXE_fcode"))
        .parent()
        .expect("bin dir")
        .to_path_buf();
    let mut path_entries = vec![bin_dir];
    if let Some(existing) = std::env::var_os("PATH") {
        path_entries.extend(std::env::split_paths(&existing));
    }
    let path = std::env::join_paths(path_entries).expect("PATH");
    // Windows IPC uses a named pipe; a filesystem path under `data/ipc`
    // cannot be created by `ServerOptions::create` and stops daemon startup
    // before the HTTP listener binds.
    let socket = if cfg!(windows) {
        PathBuf::from(format!(
            r"\\.\pipe\fcode-v110-locks-{}-{}",
            std::process::id(),
            port
        ))
    } else {
        data_dir.join("ipc").join("fcode.sock")
    };
    let output = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir.join("daemon.err"))
        .expect("daemon.err");
    Command::new(env!("CARGO_BIN_EXE_fcode-daemon"))
        .arg("--db")
        .arg(data_dir.join("fcode.sqlite3"))
        .arg("--http")
        .arg(format!("127.0.0.1:{port}"))
        .arg("--socket")
        .arg(socket)
        .env("FCODE_DATA_DIR", data_dir)
        .env("FCODE_CONFIG_DIR", config_dir)
        .env("PATH", path)
        .env_remove("VULTR_INFERENCE_API_KEY")
        .stdin(Stdio::null())
        .stdout(Stdio::from(
            output.try_clone().expect("clone daemon output"),
        ))
        .stderr(Stdio::from(output))
        .spawn()
        .expect("spawn daemon")
}

// Used only by the crash-recovery test (non-Windows).
#[cfg(not(windows))]
fn sqlite_wal_path(db: &Path) -> PathBuf {
    PathBuf::from(format!("{}-wal", db.display()))
}

#[cfg(not(windows))]
fn assert_journal_integrity(db: &Path, expected: &[SessionId]) {
    let store = MemoryStore::open(db).expect("recover SQLite store");
    assert_eq!(
        store
            .journal_mode()
            .expect("journal mode")
            .to_ascii_lowercase(),
        "wal"
    );
    let integrity = store.integrity_check().expect("integrity check");
    assert_eq!(integrity, vec!["ok".to_string()], "SQLite integrity_check");
    let sessions = store.list_sessions(u32::MAX).expect("list sessions");
    for session_id in expected {
        let summary = sessions
            .iter()
            .find(|summary| summary.id == *session_id)
            .unwrap_or_else(|| panic!("session {session_id} missing after crash"));
        let events = store
            .load_events(*session_id, 0, 100_000)
            .expect("load durable events");
        assert!(!events.is_empty(), "session {session_id} has no events");
        for (index, event) in events.iter().enumerate() {
            assert_eq!(
                event.seq,
                index as u64 + 1,
                "event sequence must be contiguous for session {session_id}"
            );
            assert_eq!(event.session_id, *session_id);
        }
        assert_eq!(
            summary.event_count, summary.last_seq,
            "summary counters must match durable events for session {session_id}"
        );
        assert_eq!(
            events.last().map(|event| event.seq),
            Some(summary.last_seq),
            "last_seq must equal the durable journal tail for session {session_id}"
        );
    }
    store.checkpoint().expect("checkpoint recovered WAL");
}

// Windows-excluded: this test holds a git commit open with a git hook, and
// fcode's Windows AppContainer sandbox grants execute to the requested
// program (git.exe) only, so no hook interpreter can start inside an agent
// command there; the scenario cannot exist on Windows. SIGKILL/WAL recovery
// itself remains covered on Windows by the v106 sigkill test.
#[cfg(not(windows))]
#[tokio::test]
async fn concurrent_sessions_sigkill_recovery_leaves_no_stale_locks_and_intact_wal() {
    let root = tempfile::tempdir().expect("tempdir");
    let repo = root.path().join("repo");
    init_repo(&repo);
    let hook = repo.join(".git").join("hooks").join("pre-commit");
    let started_marker = repo.join(".hook-started");
    let done_marker = repo.join(".hook-done");
    let release_marker = repo.join(".hook-release");
    let shell_path = |path: &Path| path.display().to_string().replace('\\', "/");
    // The hook blocks until the test releases it, so the git commit cannot
    // finish before the kill: no timing race on the queueing assertions. The
    // bounded wait also frees an orphaned hook if the test fails midway.
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\necho started > \"{}\"\ni=0\nwhile [ ! -f \"{}\" ] && [ \"$i\" -lt 150 ]; do sleep 0.2; i=$((i+1)); done\necho done > \"{}\"\nexit 1\n",
            shell_path(&started_marker),
            shell_path(&release_marker),
            shell_path(&done_marker),
        ),
    )
    .expect("hook");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook).expect("hook meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook, perms).expect("chmod");
    }

    let llm_url = spawn_fake_llm().await;
    let mut daemon = DaemonProcess::spawn(root.path(), &llm_url);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("client");
    daemon.wait_health(&client, "initial daemon startup").await;
    let cwd = repo.display().to_string();
    let (status, created_a) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/sessions", daemon.base),
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "auto",
            "surface": "cli"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created_a}");
    let session_a = SessionId::from_str(created_a["session"]["id"].as_str().expect("session a id"))
        .expect("session a uuid");
    let (status, accepted) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/sessions/{session_a}/prompt", daemon.base),
        Some(json!({"text": "git-lock operation", "async": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    let mut started = false;
    for _ in 0..100 {
        if started_marker.exists() {
            started = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(started, "pre-commit hook should start");

    let (status, created_b) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/sessions", daemon.base),
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "auto",
            "surface": "cli"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created_b}");
    let session_b = SessionId::from_str(created_b["session"]["id"].as_str().expect("session b id"))
        .expect("session b uuid");
    let (status, _) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/sessions/{session_b}/prompt", daemon.base),
        Some(json!({"text": "write-shared", "async": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Queueing is asynchronous: poll until the daemon reports the queue
    // instead of guessing with a fixed sleep.
    let mut queued = false;
    let mut locks = Value::Null;
    for _ in 0..100 {
        let (status, candidate) = http_json(
            &client,
            "GET",
            &format!("{}/api/v1/workspace-locks", daemon.base),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{candidate}");
        let held_by_a = candidate["locks"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| {
                entry["locked"] == json!(true) && entry["holder"] == json!(session_a.to_string())
            });
        let b_waits = candidate["locks"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| {
                entry["waiters"]
                    .as_array()
                    .is_some_and(|waiters| waiters.contains(&json!(session_b.to_string())))
            });
        if held_by_a && b_waits {
            queued = true;
            locks = candidate;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        queued,
        "second session should queue on the workspace lock held by the first: {locks}"
    );
    assert!(
        !repo.join("shared.txt").exists(),
        "queued write must not run while the lock is held"
    );

    daemon.kill();
    std::fs::write(&release_marker, "release\n").expect("release hook");
    for _ in 0..80 {
        if repo.join(".hook-done").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !repo.join(".git").join("index.lock").exists(),
        "git index lock must not remain after crash recovery"
    );
    let db = daemon.db_path();
    let wal = sqlite_wal_path(&db);
    assert!(
        wal.exists(),
        "SQLite WAL file must remain after SIGKILL: {}",
        wal.display()
    );
    assert!(
        std::fs::metadata(&wal).expect("wal meta").len() > 0,
        "SQLite WAL file must contain durable frames"
    );
    assert_journal_integrity(&db, &[session_a, session_b]);

    daemon.restart();
    daemon.wait_health(&client, "restarted daemon").await;
    let lock_files: Vec<_> = std::fs::read_dir(daemon.lock_dir())
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        lock_files.is_empty(),
        "unlocked lock sidecars must be cleaned on restart: {lock_files:?}"
    );
    assert!(
        !repo.join("shared.txt").exists(),
        "orphaned write must not replay after restart"
    );
    for session in [session_a, session_b] {
        let (status, snapshot) = http_json(
            &client,
            "GET",
            &format!("{}/api/v1/sessions/{session}", daemon.base),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "session recovery failed");
        let events = snapshot["events"].as_array().expect("events");
        assert!(
            events.iter().any(|event| {
                event["kind"]["type"] == "tool_call_completed"
                    && event["kind"]["data"]["ok"] == json!(false)
                    && event["kind"]["data"]["output"]
                        .as_str()
                        .unwrap_or("")
                        .contains("indeterminate")
            }),
            "orphaned tool claim must recover as indeterminate: {snapshot}"
        );
    }
    let (status, _) = http_json(
        &client,
        "GET",
        &format!("{}/api/v1/sessions/{session_a}/notes", daemon.base),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let _ = daemon.lock_dir();
    let _ = &client;
}

#[tokio::test]
async fn worktree_session_isolation_review_and_safe_teardown() {
    let root = tempfile::tempdir().expect("tempdir");
    let repo = root.path().join("repo");
    init_repo(&repo);
    let head_before = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("rev-parse");
    let head_before = String::from_utf8_lossy(&head_before.stdout)
        .trim()
        .to_string();

    let llm_url = spawn_fake_llm().await;
    let mut daemon = DaemonProcess::spawn(root.path(), &llm_url);
    // Sized to measurements, not guessed. An exec-counting harness measured
    // one worktree list request at 15 process spawns before the enumeration
    // fix (9 direct git plus 6 sandbox helpers for the two worktrees listed
    // here) and 8 after it (4 plus 4), with the per-entry configuration
    // re-probes removed. The diff path carried the same waste: it re-probed
    // the repository configuration before every git call; it now shares one
    // probe across the whole request. Windows CI spent over 10 seconds on
    // the 15-spawn shape, which timed the request out. 30 seconds leaves
    // headroom for slower runners while still failing on a genuine hang.
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .expect("client");
    daemon.wait_health(&client, "initial daemon startup").await;
    let cwd = repo.display().to_string();
    let encoded_cwd: String = url::form_urlencoded::byte_serialize(cwd.as_bytes()).collect();
    let (status, created) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/sessions", daemon.base),
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "auto",
            "surface": "cli",
            "worktree": "session-one"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["worktree"]["name"], json!("session-one"));
    assert_eq!(created["worktree"]["branch"], json!("fcode/session-one"));
    let worktree_path = PathBuf::from(created["worktree"]["path"].as_str().expect("worktree path"));
    assert!(worktree_path.exists());
    assert_eq!(
        created["session"]["cwd"].as_str(),
        Some(worktree_path.display().to_string().as_str())
    );

    let (status, listed) = http_json(
        &client,
        "GET",
        &format!("{}/api/v1/worktrees?cwd={encoded_cwd}", daemon.base),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(
        listed["worktrees"]
            .as_array()
            .is_some_and(|entries| entries
                .iter()
                .any(|entry| entry["name"] == json!("session-one")
                    && entry["branch"] == json!("fcode/session-one")
                    && entry["dirty"] == json!(false))),
        "listed worktrees: {listed}"
    );

    std::fs::write(worktree_path.join("README.md"), "seed\nupdated\n").expect("write");
    std::fs::write(worktree_path.join("extra.txt"), "extra\n").expect("write");
    let (status, inspected) = http_json(
        &client,
        "GET",
        &format!(
            "{}/api/v1/worktrees/session-one?cwd={encoded_cwd}",
            daemon.base
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{inspected}");
    assert_eq!(
        inspected["worktree"]["dirty"],
        json!(true),
        "inspected: {inspected}"
    );
    assert_eq!(
        inspected["worktree"]["unstaged"],
        json!(true),
        "inspected: {inspected}"
    );
    assert_eq!(
        inspected["worktree"]["untracked"],
        json!(true),
        "inspected: {inspected}"
    );
    assert_eq!(
        inspected["worktree"]["staged"],
        json!(false),
        "inspected: {inspected}"
    );

    let (status, diff) = http_json(
        &client,
        "GET",
        &format!(
            "{}/api/v1/worktrees/session-one/diff?cwd={encoded_cwd}",
            daemon.base
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{diff}");
    let patch = diff["diff"]["patch"].as_str().expect("patch");
    let patch_digest = diff["diff"]["patch_digest"].as_str().expect("patch digest");
    assert!(patch_digest.starts_with("sha256:"));
    assert!(patch.contains("updated"), "{patch}");
    assert!(patch.contains("extra.txt"), "{patch}");
    assert!(
        diff["diff"]["stat"]
            .as_str()
            .unwrap_or("")
            .contains("README.md")
    );

    let (status, refused) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/worktrees/session-one/apply", daemon.base),
        Some(json!({"cwd": cwd, "approved": false, "patch_digest": patch_digest})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["code"], json!("worktree_approval_required"));
    let (status, missing_digest) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/worktrees/session-one/apply", daemon.base),
        Some(json!({"cwd": cwd, "approved": true})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing_digest}");
    assert_eq!(missing_digest["code"], json!("worktree_approval_required"));

    // A change after review must invalidate the previously approved digest.
    std::fs::write(worktree_path.join("README.md"), "seed\nlate edit\n").expect("late edit");
    let (status, stale) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/worktrees/session-one/apply", daemon.base),
        Some(json!({"cwd": cwd, "approved": true, "patch_digest": patch_digest})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["code"], json!("worktree_patch_changed"));

    let (status, fresh_diff) = http_json(
        &client,
        "GET",
        &format!(
            "{}/api/v1/worktrees/session-one/diff?cwd={encoded_cwd}",
            daemon.base
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{fresh_diff}");
    let fresh_digest = fresh_diff["diff"]["patch_digest"]
        .as_str()
        .expect("fresh patch digest");
    assert_ne!(fresh_digest, patch_digest);

    let (status, applied) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/worktrees/session-one/apply", daemon.base),
        Some(json!({"cwd": cwd, "approved": true, "patch_digest": fresh_digest})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(applied["apply"]["applied"], json!(true));
    assert_eq!(applied["apply"]["merged"], json!(false));
    assert_eq!(
        std::fs::read_to_string(repo.join("README.md")).expect("read root"),
        "seed\nlate edit\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("extra.txt")).expect("read extra"),
        "extra\n"
    );
    let head_after = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("rev-parse");
    assert_eq!(
        String::from_utf8_lossy(&head_after.stdout).trim(),
        head_before,
        "applying a reviewed patch must never auto-commit or merge"
    );

    let (status, refused_remove) = http_json(
        &client,
        "DELETE",
        &format!(
            "{}/api/v1/worktrees/session-one?cwd={encoded_cwd}",
            daemon.base
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused_remove}");
    assert_eq!(refused_remove["code"], json!("worktree_dirty"));
    assert!(
        worktree_path.exists(),
        "dirty worktree must survive refused teardown"
    );

    let (status, removed) = http_json(
        &client,
        "DELETE",
        &format!(
            "{}/api/v1/worktrees/session-one?cwd={encoded_cwd}&force=true",
            daemon.base
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert!(!worktree_path.exists());
}
