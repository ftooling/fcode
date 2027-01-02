// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Optional, fail-safe post-edit LSP diagnostics.
//!
//! The manager is deliberately best-effort: missing binaries, disabled mode,
//! denied authorization, startup failures, protocol errors, and timeouts all
//! degrade to `None` so file edits never fail because of a language server.
//!
//! A language server can execute repository code, so the dispatcher starts or
//! reuses one only when the session may run shell commands without an approval
//! question under the same `run_command` authorization (shell enabled, a
//! prompt-free permission mode, and an allowlisted resolved server name). The
//! process always runs inside the `run_command` OS sandbox helper with
//! workspace access and restricted network (on Linux Landlock refuses TCP
//! bind/connect; UDP and other socket families are not covered there), and a
//! warm server is retired instead of reused when that permission is gone.
//! rust-analyzer settings additionally disable build scripts, proc macros,
//! and check-on-save.
//!
//! Each warm server runs in its own process group on Unix and inside a
//! kill-on-close Windows Job Object, created suspended and assigned before it
//! resumes, so dropping or shutting down the manager terminates the full tree.
//! On Unix the reaper detects a self-exited leader with `waitid(WNOWAIT)`,
//! kills the process group while the unreaped child still pins its identity,
//! and only then reaps it. A diagnostics timeout retires the server so a late
//! unversioned publication cannot be attributed to the next edit. All
//! per-server growth is bounded: header lines and messages are capped, queued
//! message bytes stay under a budget (and a dropped message is never reported
//! as "no problems"), and open documents plus warm servers are kept in LRU
//! maps whose evicted entries are terminated.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStdin;
#[cfg(unix)]
use tokio::process::ChildStdout;
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use tokio::task::JoinHandle;
use tokio::time::Instant;

const INIT_TIMEOUT: Duration = Duration::from_secs(2);
const DIAGNOSTICS_TIMEOUT: Duration = Duration::from_millis(1200);
const STDIN_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(unix)]
const REAPER_POLL: Duration = Duration::from_millis(100);
const MAX_DIAGNOSTICS: usize = 12;
const MAX_DIAGNOSTIC_MESSAGE_CHARS: usize = 240;
const MAX_LSP_OUTPUT_BYTES: usize = 4096;
const MAX_LSP_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_LSP_HEADER_LINES: usize = 64;
const MAX_LSP_HEADER_LINE_BYTES: usize = 4096;
/// Total body bytes the reader task may keep queued for one server. Without
/// this bound the 256-slot channel could retain ~2 GiB of 8 MiB messages.
const MAX_LSP_QUEUED_BYTES: usize = 2 * 1024 * 1024;
/// LRU cap on documents announced to one warm server.
const MAX_OPEN_DOCUMENTS: usize = 16;
/// LRU cap on warm servers kept by one manager.
const MAX_WARM_SERVERS: usize = 4;
/// Spawn flag for Windows children: no console window. Never combine it with
/// `DETACHED_PROCESS`; Windows then ignores `CREATE_NO_WINDOW`.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Spawn flag for Windows children: create the process suspended so it can
/// be assigned to the kill-on-close job before it runs or spawns descendants.
#[cfg(windows)]
const CREATE_SUSPENDED: u32 = 0x0000_0004;

/// Languages with a supported out-of-the-box language server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LspLanguage {
    Rust,
    TypeScript,
    Python,
}

impl LspLanguage {
    fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "rs" => Some(Self::Rust),
            "ts" | "tsx" | "js" | "jsx" | "mts" | "cts" | "mjs" | "cjs" => Some(Self::TypeScript),
            "py" | "pyi" => Some(Self::Python),
            _ => None,
        }
    }

    fn language_id(self, path: &Path) -> &'static str {
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase);
        match (self, extension.as_deref()) {
            (Self::Rust, _) => "rust",
            (Self::Python, _) => "python",
            (Self::TypeScript, Some("tsx")) => "typescriptreact",
            (Self::TypeScript, Some("jsx")) => "javascriptreact",
            (Self::TypeScript, Some("js" | "mjs" | "cjs")) => "javascript",
            (Self::TypeScript, _) => "typescript",
        }
    }

    fn default_candidates(self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Self::Rust => &[("rust-analyzer", &[])],
            Self::TypeScript => &[("typescript-language-server", &["--stdio"])],
            Self::Python => &[
                ("pyright-langserver", &["--stdio"]),
                ("pyright", &["--stdio"]),
            ],
        }
    }
}

/// Rust-analyzer settings that keep repository code from running even inside
/// the sandbox: no build scripts, no proc-macro server, no check-on-save.
fn rust_analyzer_config() -> Value {
    json!({
        "cargo": {"buildScripts": {"enable": false}},
        "procMacro": {"enable": false},
        "checkOnSave": false
    })
}

fn initialization_options(language: LspLanguage) -> Option<Value> {
    match language {
        LspLanguage::Rust => Some(rust_analyzer_config()),
        LspLanguage::TypeScript | LspLanguage::Python => None,
    }
}

fn configuration_value(language: LspLanguage, section: Option<&str>) -> Value {
    match (language, section) {
        (LspLanguage::Rust, Some("rust-analyzer")) => rust_analyzer_config(),
        _ => Value::Null,
    }
}

#[derive(Debug, Clone)]
struct ServerCommand {
    program: String,
    args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ServerKey {
    language: LspLanguage,
    root: PathBuf,
}

/// Teardown authority for one spawned language server process tree.
///
/// On Unix the guard owns the not-yet-reaped [`tokio::process::Child`]. A
/// group kill may only run while the child is still owned and unreaped: the
/// kernel cannot hand that pid (and therefore that process group id) to an
/// unrelated process before we reap it, so the `kill` can never signal a
/// reused pid. Once the background reaper or `kill()` has taken the child,
/// no signal is ever sent again.
struct ProcessGuard {
    killed: AtomicBool,
    #[cfg(unix)]
    child: StdMutex<Option<std::process::Child>>,
    #[cfg(not(unix))]
    pid: u32,
    #[cfg(windows)]
    job: StdMutex<Option<fcode_winjob::JobObject>>,
}

impl ProcessGuard {
    #[cfg(unix)]
    fn new(child: std::process::Child) -> Self {
        Self {
            killed: AtomicBool::new(false),
            child: StdMutex::new(Some(child)),
        }
    }

    #[cfg(not(unix))]
    fn new(pid: u32) -> Self {
        Self {
            killed: AtomicBool::new(false),
            pid,
            #[cfg(windows)]
            job: StdMutex::new(None),
        }
    }

    #[cfg(windows)]
    fn attach_job(&self, job: fcode_winjob::JobObject) {
        *self.job.lock().unwrap_or_else(|error| error.into_inner()) = Some(job);
    }

    fn kill(&self) {
        if self.killed.swap(true, Ordering::AcqRel) {
            return;
        }
        #[cfg(unix)]
        {
            let mut slot = self.child.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(mut child) = slot.take() {
                // The child is still ours and unreaped, so its process group
                // cannot belong to a recycled pid. The shared helper sends the
                // kernel `kill` syscall; the child was spawned with
                // `process_group(0)`, so its group id equals its pid.
                let _ = fcode_winjob::kill_process_group(child.id());
                let _ = child.kill();
                let _ = child.wait();
                drop(child);
            }
        }
        #[cfg(windows)]
        {
            let _ = self.pid;
            let job = self
                .job
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take();
            if let Some(job) = job {
                let _ = job.terminate();
                drop(job);
            }
        }
        #[cfg(not(any(unix, windows)))]
        let _ = self.pid;
    }
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Reports whether the direct child `pid` has exited without reaping it.
#[cfg(unix)]
fn leader_exited_unreaped(pid: u32) -> bool {
    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    let Some(pid) = rustix::process::Pid::from_raw(raw) else {
        return false;
    };
    match rustix::process::waitid(
        rustix::process::WaitId::Pid(pid),
        rustix::process::WaitIdOptions::EXITED
            | rustix::process::WaitIdOptions::NOWAIT
            | rustix::process::WaitIdOptions::NOHANG,
    ) {
        Ok(Some(status)) => status.exited() || status.killed() || status.dumped(),
        _ => false,
    }
}

/// Reaps the warm child without ever racing a group kill: the child is taken
/// out of the guard slot only under the same lock `kill()` uses, so exactly
/// one of the two paths owns the child and a signal always precedes the reap.
/// When the leader exits on its own, `waitid(WNOWAIT)` detects the exit and
/// the process group is killed while the unreaped zombie still pins the pgid.
#[cfg(unix)]
async fn reap_warm_child(guard: Arc<ProcessGuard>) {
    loop {
        {
            let mut slot = guard
                .child
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let Some(child) = slot.as_mut() else {
                return;
            };
            let pid = child.id();
            if leader_exited_unreaped(pid) {
                let _ = fcode_winjob::kill_process_group(pid);
                let _ = child.try_wait();
                *slot = None;
                return;
            }
        }
        tokio::time::sleep(REAPER_POLL).await;
    }
}

/// One inbound LSP message plus its body size for queue accounting.
struct QueuedMessage {
    bytes: usize,
    value: Value,
}

/// Why a diagnostics request did not produce a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiagnosticsError {
    /// No publication arrived before the deadline. The server may still send
    /// an unversioned publication for this edit later, so it must not be reused.
    TimedOut,
    /// The stream lost or corrupted messages, or a server request overran the
    /// deadline. The result cannot be trusted as a clean file.
    Failed,
    /// The warm entry was poisoned by a cancelled exchange or an intended
    /// retirement before this exchange began. The caller must drop its
    /// handle and retry on a fresh server instead of reading this server's
    /// queue, which may hold a publication that belongs to no live edit.
    Untrusted,
}

/// LRU of documents announced to one server: URI -> last sent version.
/// Evicting a document must produce a `textDocument/didClose` so the server
/// releases its own copy.
#[derive(Default)]
struct DocumentVersions {
    entries: VecDeque<(String, i64)>,
    /// Per-server monotonic version source. A reopened document must never
    /// receive a version an earlier open already used: the server may still
    /// publish a late `publishDiagnostics` for that open, and a repeated
    /// version would let the client attribute it to the reopened document.
    next: i64,
}

impl DocumentVersions {
    /// Registers `uri` as the most recently used document. Returns whether it
    /// was already open, the version to send, and a URI that must be closed.
    /// The version comes from the per-server counter, so it never repeats for
    /// one server, not even across a close and reopen.
    fn touch(&mut self, uri: &str) -> (bool, i64, Option<String>) {
        self.next += 1;
        let version = self.next;
        if let Some(index) = self.entries.iter().position(|(open, _)| open == uri) {
            let (open, _) = self.entries.remove(index).expect("index from position");
            self.entries.push_back((open, version));
            return (true, version, None);
        }
        let evicted = if self.entries.len() >= MAX_OPEN_DOCUMENTS {
            self.entries.pop_front().map(|(open, _)| open)
        } else {
            None
        };
        self.entries.push_back((uri.to_string(), version));
        (false, version, evicted)
    }
}

/// LRU map keeping at most `MAX_WARM_SERVERS` entries.
struct WarmServers<V> {
    entries: HashMap<ServerKey, V>,
    order: VecDeque<ServerKey>,
}

impl<V> Default for WarmServers<V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }
}

impl<V: Clone> WarmServers<V> {
    fn get(&mut self, key: &ServerKey) -> Option<V> {
        let entry = self.entries.get(key)?.clone();
        self.touch(key);
        Some(entry)
    }

    fn touch(&mut self, key: &ServerKey) {
        if self.entries.contains_key(key) {
            self.order.retain(|candidate| candidate != key);
            self.order.push_back(key.clone());
        }
    }

    /// Inserts an entry and returns the least recently used entry when the
    /// map exceeded its cap.
    fn insert(&mut self, key: ServerKey, value: V) -> Option<V> {
        self.order.retain(|candidate| candidate != &key);
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
        if self.entries.len() > MAX_WARM_SERVERS
            && let Some(oldest) = self.order.pop_front()
        {
            return self.entries.remove(&oldest);
        }
        None
    }

    fn remove(&mut self, key: &ServerKey) -> Option<V> {
        self.order.retain(|candidate| candidate != key);
        self.entries.remove(key)
    }

    fn drain(&mut self) -> Vec<V> {
        self.order.clear();
        self.entries.drain().map(|(_, value)| value).collect()
    }
}

/// Reserves `bytes` of queue budget, failing when the total would exceed
/// `cap`. Plain CAS loop: `fetch_update`/`try_update` are deprecated/too new
/// for the workspace MSRV respectively.
fn reserve_queue_bytes(counter: &AtomicUsize, bytes: usize, cap: usize) -> bool {
    let mut current = counter.load(Ordering::Acquire);
    loop {
        let Some(next) = current.checked_add(bytes) else {
            return false;
        };
        if next > cap {
            return false;
        }
        match counter.compare_exchange(current, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return true,
            Err(actual) => current = actual,
        }
    }
}

fn release_queue_bytes(counter: &AtomicUsize, bytes: usize) {
    let mut current = counter.load(Ordering::Acquire);
    loop {
        let next = current.saturating_sub(bytes);
        match counter.compare_exchange(current, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return,
            Err(actual) => current = actual,
        }
    }
}

struct LspServer {
    language: LspLanguage,
    guard: Arc<ProcessGuard>,
    stdin: ChildStdin,
    rx: mpsc::Receiver<QueuedMessage>,
    queue_bytes: Arc<AtomicUsize>,
    /// Sticky flag: at least one inbound message was dropped or the stream
    /// became unreadable. Diagnostics must then fail instead of claiming the
    /// file has no problems.
    dropped: Arc<AtomicBool>,
    /// Poison switch shared with the manager (see `WarmHandle`): a
    /// cancelled exchange sets it while still holding the async lock, and
    /// every intentional retirement sets it before releasing the lock or
    /// removing the map entry. `diagnostics` checks it on entry so a caller
    /// that queued on the mutex never starts an exchange over the previous
    /// holder's leftovers, and `get_or_start` refuses to reuse the entry.
    untrusted: Arc<AtomicBool>,
    /// The result of this exchange was accepted from a publication without
    /// `version`. The server may hold further publications for the same
    /// edit, and those would pass the URI and version checks of a later
    /// edit, so the manager retires the server after delivering the result.
    unversioned_result: bool,
    reader_task: Option<JoinHandle<()>>,
    next_id: i64,
    documents: DocumentVersions,
    diagnostics_timeout: Duration,
}

impl LspServer {
    async fn start(command: ServerCommand, root: PathBuf, language: LspLanguage) -> Option<Self> {
        // Only platforms with an OS sandbox for `run_command` may start a
        // language server; unsupported hosts fail closed without spawning.
        if !cfg!(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        )) {
            return None;
        }
        let root_uri = url::Url::from_directory_path(&root).ok()?.to_string();
        let root_name = root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("workspace")
            .to_string();
        let temp_dir = root.join(fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME);
        let _ = std::fs::create_dir_all(&temp_dir);

        // Servers always run through the same sandbox helper as `run_command`,
        // with workspace access and restricted network (see the module
        // documentation: Landlock refuses TCP on Linux, not UDP).
        let mut child_command =
            crate::dispatcher::sandboxed_command(&command.program, &command.args, &root, false)
                .ok()?;
        child_command
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env_clear();
        // PATH is forwarded filtered (see `sanitize_path_for_child`): the
        // resolver above refuses untrusted entries, and the child environment
        // must not reintroduce them for the server's own interpreter lookups.
        if let Some(path) = sanitize_path_for_child(std::env::var_os("PATH").as_deref(), &root) {
            child_command.env("PATH", path);
        }
        for key in [
            "HOME",
            "USERPROFILE",
            "SYSTEMROOT",
            "PATHEXT",
            "APPDATA",
            "LOCALAPPDATA",
            "RUSTUP_HOME",
            "CARGO_HOME",
            "NODE_PATH",
            "NVM_DIR",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
            "XDG_DATA_HOME",
            "LANG",
            "LC_ALL",
        ] {
            if let Some(value) = std::env::var_os(key) {
                child_command.env(key, value);
            }
        }
        if let Some(cargo_home) = crate::dispatcher::isolated_cargo_home_for_workspace(&root) {
            child_command.env("CARGO_HOME", cargo_home);
        }
        child_command
            .env("TMPDIR", &temp_dir)
            .env("TMP", &temp_dir)
            .env("TEMP", &temp_dir);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            child_command.process_group(0);
        }
        #[cfg(unix)]
        let mut child = child_command.spawn().ok()?;
        #[cfg(not(unix))]
        let (mut child, job) = {
            // Windows children need tokio's overlapped named pipes: std
            // anonymous pipes cannot be registered with the tokio driver.
            let mut command: tokio::process::Command = child_command.into();
            #[cfg(windows)]
            command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
            let mut child = command.spawn().ok()?;
            let job = match fcode_winjob::JobObject::create() {
                Ok(job) => job,
                Err(_) => {
                    let _ = child.start_kill();
                    return None;
                }
            };
            // The suspended process is assigned to the kill-on-close job
            // before it can run or create any descendant, then resumed.
            #[cfg(windows)]
            {
                let assigned = child
                    .raw_handle()
                    .map(|handle| job.assign_and_resume(handle))
                    .unwrap_or_else(|| Err(std::io::Error::other("child already exited")));
                if assigned.is_err() {
                    let _ = child.start_kill();
                    return None;
                }
            }
            (child, job)
        };
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        #[cfg(unix)]
        let guard = Arc::new(ProcessGuard::new(child));
        #[cfg(not(unix))]
        let guard = {
            let pid = child.id().unwrap_or_default();
            let guard = Arc::new(ProcessGuard::new(pid));
            #[cfg(windows)]
            guard.attach_job(job);
            #[cfg(not(windows))]
            drop(job);
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
            guard
        };
        // Unix hands out anonymous pipes that must be registered with tokio
        // here; Windows children already use tokio's overlapped pipes.
        #[cfg(unix)]
        let stdin = stdin.and_then(|stdin| ChildStdin::from_std(stdin).ok());
        #[cfg(not(unix))]
        let stdin = stdin;
        let Some(stdin) = stdin else {
            guard.kill();
            return None;
        };
        #[cfg(unix)]
        let stdout = stdout.and_then(|stdout| ChildStdout::from_std(stdout).ok());
        #[cfg(not(unix))]
        let stdout = stdout;
        let Some(stdout) = stdout else {
            guard.kill();
            return None;
        };
        #[cfg(unix)]
        {
            let reaper_guard = Arc::clone(&guard);
            tokio::spawn(reap_warm_child(reaper_guard));
        }
        let (tx, rx) = mpsc::channel(256);
        let queue_bytes = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        let reader_task = tokio::spawn(reader_task(
            BufReader::new(stdout),
            tx,
            Arc::clone(&queue_bytes),
            Arc::clone(&dropped),
        ));
        let mut server = Self {
            language,
            guard,
            stdin,
            rx,
            queue_bytes,
            dropped,
            untrusted: Arc::new(AtomicBool::new(false)),
            unversioned_result: false,
            reader_task: Some(reader_task),
            next_id: 1,
            documents: DocumentVersions::default(),
            diagnostics_timeout: DIAGNOSTICS_TIMEOUT,
        };

        let mut initialize = json!({
            "processId": std::process::id(),
            "clientInfo": {"name": "fcode", "version": env!("CARGO_PKG_VERSION")},
            "rootUri": root_uri,
            "rootPath": root.to_string_lossy(),
            "workspaceFolders": [{"uri": root_uri, "name": root_name}],
            "capabilities": {
                "workspace": {
                    "workspaceFolders": true,
                    "configuration": true
                },
                "textDocument": {
                    "synchronization": {
                        "dynamicRegistration": false,
                        "willSave": false,
                        "willSaveWaitUntil": false,
                        "didSave": false
                    },
                    "publishDiagnostics": {
                        "relatedInformation": false,
                        "versionSupport": true
                    }
                },
                "window": {"workDoneProgress": true}
            }
        });
        if let Some(options) = initialization_options(language) {
            initialize["initializationOptions"] = options;
        }
        if server
            .request("initialize", initialize, INIT_TIMEOUT)
            .await
            .is_err()
        {
            server.shutdown();
            return None;
        }
        if server.notify("initialized", json!({})).await.is_err() {
            server.shutdown();
            return None;
        }
        if language == LspLanguage::Rust {
            let params = json!({
                "settings": {"rust-analyzer": rust_analyzer_config()}
            });
            if server
                .notify("workspace/didChangeConfiguration", params)
                .await
                .is_err()
            {
                server.shutdown();
                return None;
            }
        }
        Some(server)
    }

    fn shutdown(&mut self) {
        self.guard.kill();
        if let Some(task) = self.reader_task.take() {
            task.abort();
        }
    }

    async fn write_message(&mut self, value: &Value) -> Result<(), ()> {
        let body = serde_json::to_vec(value).map_err(|_| ())?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        // A server that stops draining stdin must not block tool dispatch:
        // the pipe write can wait forever, so cap it.
        let write = async {
            self.stdin
                .write_all(header.as_bytes())
                .await
                .map_err(|_| ())?;
            self.stdin.write_all(&body).await.map_err(|_| ())?;
            self.stdin.flush().await.map_err(|_| ())
        };
        tokio::time::timeout(STDIN_WRITE_TIMEOUT, write)
            .await
            .map_err(|_| ())?
    }

    fn release_queue(&self, bytes: usize) {
        release_queue_bytes(&self.queue_bytes, bytes);
    }

    async fn next_until(&mut self, deadline: Instant) -> Option<Value> {
        if Instant::now() >= deadline {
            return None;
        }
        let message = match tokio::time::timeout_at(deadline, self.rx.recv()).await {
            Ok(Some(message)) => message,
            _ => return None,
        };
        self.release_queue(message.bytes);
        Some(message.value)
    }

    async fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, ()> {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        self.write_message(&message).await?;
        let deadline = Instant::now() + timeout;
        loop {
            if self.dropped.load(Ordering::Acquire) {
                return Err(());
            }
            let incoming = self.next_until(deadline).await.ok_or(())?;
            if self.dropped.load(Ordering::Acquire) {
                return Err(());
            }
            if incoming.get("method").is_none()
                && incoming.get("id").and_then(Value::as_i64) == Some(id)
            {
                if incoming.get("error").is_some() {
                    return Err(());
                }
                return Ok(incoming.get("result").cloned().unwrap_or(Value::Null));
            }
            self.handle_incoming(&incoming, deadline).await?;
        }
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), ()> {
        let message = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        });
        self.write_message(&message).await
    }

    async fn handle_incoming(&mut self, message: &Value, deadline: Instant) -> Result<(), ()> {
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return Ok(());
        };
        let Some(id) = message.get("id").cloned() else {
            return Ok(());
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(());
        }
        let result = if method == "workspace/configuration" {
            let values = message
                .pointer("/params/items")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .map(|item| {
                            configuration_value(
                                self.language,
                                item.get("section").and_then(Value::as_str),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            json!(values)
        } else {
            Value::Null
        };
        let response = json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        });
        tokio::time::timeout(remaining, self.write_message(&response))
            .await
            .map_err(|_| ())?
    }

    async fn diagnostics(
        &mut self,
        workspace_root: &Path,
        path: &Path,
    ) -> Result<Option<String>, DiagnosticsError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(_) => return Ok(None),
        };
        let uri = match url::Url::from_file_path(path) {
            Ok(uri) => uri.to_string(),
            Err(_) => return Ok(None),
        };
        if self.untrusted.load(Ordering::Acquire) {
            return Err(DiagnosticsError::Untrusted);
        }
        if self.dropped.load(Ordering::Acquire) {
            return Err(DiagnosticsError::Failed);
        }
        let (open, version, evicted) = self.documents.touch(&uri);
        if let Some(closed_uri) = evicted {
            let params = json!({ "textDocument": { "uri": closed_uri } });
            self.notify("textDocument/didClose", params)
                .await
                .map_err(|()| DiagnosticsError::Failed)?;
        }
        let version = if open {
            let params = json!({
                "textDocument": {"uri": uri, "version": version},
                "contentChanges": [{"text": text}]
            });
            self.notify("textDocument/didChange", params)
                .await
                .map_err(|()| DiagnosticsError::Failed)?;
            version
        } else {
            let language_id = self.language.language_id(path);
            let params = json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": version,
                    "text": text
                }
            });
            self.notify("textDocument/didOpen", params)
                .await
                .map_err(|()| DiagnosticsError::Failed)?;
            version
        };

        let deadline = Instant::now() + self.diagnostics_timeout;
        loop {
            if self.dropped.load(Ordering::Acquire) {
                return Err(DiagnosticsError::Failed);
            }
            let Some(message) = self.next_until(deadline).await else {
                if self.rx.is_closed() {
                    return Err(DiagnosticsError::Failed);
                }
                // A dropped message may have been this document's diagnostics.
                // Timeouts after a drop must fail (tearing the server down)
                // instead of reporting the file as problem-free.
                if self.dropped.load(Ordering::Acquire) {
                    return Err(DiagnosticsError::Failed);
                }
                // A timed-out server may still publish unversioned diagnostics
                // for this edit; retire it instead of attributing that late
                // publication to the next edit.
                return Err(DiagnosticsError::TimedOut);
            };
            if self.dropped.load(Ordering::Acquire) {
                return Err(DiagnosticsError::Failed);
            }
            let Some(method) = message.get("method").and_then(Value::as_str) else {
                continue;
            };
            if message.get("id").is_some() {
                self.handle_incoming(&message, deadline)
                    .await
                    .map_err(|()| DiagnosticsError::Failed)?;
                continue;
            }
            if method != "textDocument/publishDiagnostics" {
                continue;
            }
            let params = message.get("params");
            if params
                .and_then(|params| params.get("uri"))
                .and_then(Value::as_str)
                != Some(uri.as_str())
            {
                continue;
            }
            if let Some(published_version) = params
                .and_then(|params| params.get("version"))
                .and_then(Value::as_i64)
                && published_version < version
            {
                continue;
            }
            if params
                .and_then(|params| params.get("version"))
                .and_then(Value::as_i64)
                .is_none()
            {
                // An unversioned result cannot be tied to this exchange
                // once it returns: any further publication the server
                // queued for the same edit would pass the URI and version
                // checks of the next one. Mark the server so the manager
                // retires it after delivering this result.
                self.unversioned_result = true;
            }
            let Some(diagnostics) = params
                .and_then(|params| params.get("diagnostics"))
                .and_then(Value::as_array)
            else {
                // The protocol requires a diagnostics array; `null`, a missing
                // field, or a non-array proves the server does not follow the
                // contract, so the file may not be reported as clean.
                return Err(DiagnosticsError::Failed);
            };
            let formatted = format_diagnostics(workspace_root, path, diagnostics);
            if self.dropped.load(Ordering::Acquire) {
                return Err(DiagnosticsError::Failed);
            }
            return Ok(formatted);
        }
    }
}

impl Drop for LspServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Cancellation-safe cleanup for one in-flight exchange. The engine drops
/// the dispatch future when session cancellation wins its race
/// (`fcode-core` engine tools), which can abandon `LspServer::diagnostics`
/// between a written `didChange` and its publication, leaving the warm
/// server with an unattributable publication queued, or with a partial
/// protocol frame in its stdin. Unless the exchange completed and disarmed
/// the guard, dropping it poisons the shared flag and terminates the
/// process.
///
/// Both actions are deliberately lock-free. `diagnostics_after_edit`
/// declares this guard after taking the async lock, so the guard drops
/// while the cancelled task still holds the lock permit: a caller queued
/// on the mutex observes the poison when it acquires the lock, and the
/// `ProcessGuard` termination cannot be skipped by a racing lock holder.
struct ExchangeGuard {
    untrusted: Option<Arc<AtomicBool>>,
    proc: Option<Arc<ProcessGuard>>,
}

impl Drop for ExchangeGuard {
    fn drop(&mut self) {
        let Some(untrusted) = self.untrusted.take() else {
            return;
        };
        untrusted.store(true, Ordering::Release);
        if let Some(proc) = self.proc.take() {
            proc.kill();
        }
    }
}

async fn reader_task<R: AsyncBufRead + Unpin>(
    mut reader: R,
    tx: mpsc::Sender<QueuedMessage>,
    queue_bytes: Arc<AtomicUsize>,
    dropped: Arc<AtomicBool>,
) {
    loop {
        let (bytes, value) = match read_message(&mut reader).await {
            Ok(Some(message)) => message,
            Ok(None) => break,
            Err(_) => {
                // Malformed, oversized, or truncated input means the stream
                // can no longer be trusted to report a clean file.
                dropped.store(true, Ordering::Release);
                break;
            }
        };
        // Reserve queue budget before enqueue so the queued bytes can never
        // exceed the cap; messages over budget are dropped unqueued and the
        // drop is recorded so a later timeout cannot mean "no problems".
        if !reserve_queue_bytes(&queue_bytes, bytes, MAX_LSP_QUEUED_BYTES) {
            dropped.store(true, Ordering::Release);
            break;
        }
        match tx.try_send(QueuedMessage { bytes, value }) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                release_queue_bytes(&queue_bytes, bytes);
                dropped.store(true, Ordering::Release);
                break;
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                release_queue_bytes(&queue_bytes, bytes);
                break;
            }
        }
    }
}

/// Reads one header line, bounded by `MAX_LSP_HEADER_LINE_BYTES`. Returns
/// `Ok(None)` only on a clean end of stream at a line boundary.
async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if line.is_empty() {
                return Ok(None);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "truncated LSP header",
            ));
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.map_or(available.len(), |index| index + 1);
        if line.len() + take > MAX_LSP_HEADER_LINE_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "LSP header line exceeds size limit",
            ));
        }
        line.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline.is_some() {
            return Ok(Some(line));
        }
    }
}

async fn read_message<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> std::io::Result<Option<(usize, Value)>> {
    let mut content_length: Option<usize> = None;
    let mut header_lines = 0usize;
    loop {
        let Some(line) = read_bounded_line(reader).await? else {
            if header_lines == 0 {
                return Ok(None);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "truncated LSP header",
            ));
        };
        header_lines += 1;
        if header_lines > MAX_LSP_HEADER_LINES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "too many LSP header lines",
            ));
        }
        let text = std::str::from_utf8(&line).map_err(std::io::Error::other)?;
        let trimmed = text.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':')
            && name.eq_ignore_ascii_case("Content-Length")
        {
            let length = value
                .trim()
                .parse::<usize>()
                .map_err(std::io::Error::other)?;
            content_length = Some(length);
        }
    }
    let length = content_length.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "missing LSP Content-Length",
        )
    })?;
    if length > MAX_LSP_MESSAGE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "LSP message exceeds size limit",
        ));
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).await?;
    let value = serde_json::from_slice(&body).map_err(std::io::Error::other)?;
    Ok(Some((length, value)))
}

/// Drops control characters from server-controlled text before it reaches
/// the terminal: escape sequences carried in a diagnostic message or baked
/// into a crafted file name must not drive the renderer.
fn strip_control_characters(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).collect()
}

fn format_diagnostics(workspace_root: &Path, path: &Path, diagnostics: &[Value]) -> Option<String> {
    if diagnostics.is_empty() {
        return None;
    }
    let total = diagnostics.len();
    let display = strip_control_characters(
        &path
            .strip_prefix(workspace_root)
            .unwrap_or(path)
            .display()
            .to_string(),
    );
    let mut out = format!("[lsp] {display}: {total} diagnostic(s)");
    for diagnostic in diagnostics.iter().take(MAX_DIAGNOSTICS) {
        let line = diagnostic
            .pointer("/range/start/line")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .saturating_add(1);
        let column = diagnostic
            .pointer("/range/start/character")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .saturating_add(1);
        let severity = match diagnostic.get("severity").and_then(Value::as_u64) {
            Some(2) => "warning",
            Some(3) => "info",
            Some(4) => "hint",
            _ => "error",
        };
        let message = diagnostic
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("diagnostic");
        let collapsed = message.split_whitespace().collect::<Vec<_>>().join(" ");
        let message = truncate_chars(
            &strip_control_characters(&collapsed),
            MAX_DIAGNOSTIC_MESSAGE_CHARS,
        );
        out.push_str(&format!(
            "\n{display}:{line}:{column}: {severity}: {message}"
        ));
    }
    if total > MAX_DIAGNOSTICS {
        out.push_str(&format!(
            "\n... {} more diagnostic(s)",
            total - MAX_DIAGNOSTICS
        ));
    }
    truncate_bytes(&mut out, MAX_LSP_OUTPUT_BYTES);
    Some(out)
}

fn truncate_chars(value: &str, max: usize) -> String {
    let mut chars = value.chars();
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

fn truncate_bytes(value: &mut String, max: usize) {
    if value.len() <= max {
        return;
    }
    let mut end = max;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value.truncate(end);
}

#[derive(Clone)]
struct ServerEntry {
    server: Arc<AsyncMutex<LspServer>>,
    guard: Arc<ProcessGuard>,
    command: ServerCommand,
    /// Same `Arc` as `LspServer::untrusted`; readable without the lock so
    /// reuse checks and retirement do not need to win the mutex.
    untrusted: Arc<AtomicBool>,
}

/// Live handle returned by `get_or_start`: the server mutex plus the two
/// shared objects an exchange needs for lock-free cleanup (poison flag and
/// process guard), so cancellation remains effective while another task
/// holds or takes the mutex.
struct WarmHandle {
    server: Arc<AsyncMutex<LspServer>>,
    untrusted: Arc<AtomicBool>,
    proc: Arc<ProcessGuard>,
}

/// Terminates an evicted or removed server: first the process tree, then the
/// reader task when the lock is free. A locked server is held by a live
/// request; killing the process makes that request fail and its holder runs
/// the shutdown path itself.
async fn retire_server(entry: ServerEntry) {
    entry.guard.kill();
    if let Ok(mut server) = entry.server.try_lock() {
        server.shutdown();
    }
}

/// Optional manager for warm, workspace-scoped LSP server processes.
pub struct LspManager {
    enabled: bool,
    shutdown: AtomicBool,
    overrides: HashMap<LspLanguage, ServerCommand>,
    servers: StdMutex<WarmServers<ServerEntry>>,
    failed: StdMutex<HashSet<ServerKey>>,
    diagnostics_timeout: Duration,
}

impl Default for LspManager {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for LspManager {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self
            .servers
            .lock()
            .map(|servers| servers.entries.len())
            .unwrap_or(0);
        formatter
            .debug_struct("LspManager")
            .field("enabled", &self.enabled)
            .field("servers", &count)
            .finish()
    }
}

impl LspManager {
    /// Create an enabled manager. Spawning stays lazy until a supported file
    /// edit occurs.
    #[must_use]
    pub fn new() -> Self {
        Self {
            enabled: true,
            shutdown: AtomicBool::new(false),
            overrides: HashMap::new(),
            servers: StdMutex::new(WarmServers::default()),
            failed: StdMutex::new(HashSet::new()),
            diagnostics_timeout: DIAGNOSTICS_TIMEOUT,
        }
    }

    /// Create a manager that always returns no diagnostics.
    #[must_use]
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            shutdown: AtomicBool::new(false),
            overrides: HashMap::new(),
            servers: StdMutex::new(WarmServers::default()),
            failed: StdMutex::new(HashSet::new()),
            diagnostics_timeout: DIAGNOSTICS_TIMEOUT,
        }
    }

    /// Build an enabled manager when `FCODE_LSP` is explicitly set to a truthy
    /// value (`1`, `true`, `yes`, `on`, `enabled`). Unset or falsy values keep
    /// diagnostics disabled.
    ///
    /// Enabling the manager does not grant execution rights: the dispatcher
    /// starts or reuses a server only for a session that may run shell
    /// commands without an approval question through the `run_command`
    /// allowlist, and always inside the OS sandbox used by `run_command`.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let value = std::env::var("FCODE_LSP").ok()?;
        let enabled = matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on" | "enabled"
        );
        enabled.then(Self::new)
    }

    /// Override the language server command for one language.
    #[must_use]
    pub fn with_command<I, S>(
        mut self,
        language: LspLanguage,
        program: impl Into<String>,
        args: I,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.overrides.insert(
            language,
            ServerCommand {
                program: program.into(),
                args: args.into_iter().map(Into::into).collect(),
            },
        );
        self
    }

    /// Whether the manager can attempt to start servers.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled && !self.shutdown.load(Ordering::Acquire)
    }

    fn resolve_command(
        &self,
        language: LspLanguage,
        workspace_root: &Path,
    ) -> Option<ServerCommand> {
        if let Some(command) = self.overrides.get(&language) {
            // An override may name an absolute executable directly; a bare
            // name must still resolve through the hardened PATH lookup. Never
            // fall back to the raw name: the child would resolve it against
            // the workspace directory.
            let program = resolve_program(&command.program, workspace_root)?;
            return Some(ServerCommand {
                program: program.to_string_lossy().into_owned(),
                args: command.args.clone(),
            });
        }
        for (program, args) in language.default_candidates() {
            if let Some(path) = resolve_program(program, workspace_root) {
                return Some(ServerCommand {
                    program: path.to_string_lossy().into_owned(),
                    args: args.iter().map(|arg| (*arg).to_string()).collect(),
                });
            }
        }
        None
    }

    async fn get_or_start<F>(
        &self,
        language: LspLanguage,
        root: PathBuf,
        authorize: &F,
    ) -> Option<WarmHandle>
    where
        F: Fn(&str, &[String]) -> bool,
    {
        if !self.is_enabled() {
            return None;
        }
        let key = ServerKey {
            language,
            root: root.clone(),
        };
        {
            let failed = self
                .failed
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if failed.contains(&key) {
                return None;
            }
        }
        let existing = {
            let mut servers = self
                .servers
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            servers.get(&key)
        };
        if let Some(entry) = existing {
            if !authorize(&entry.command.program, &entry.command.args) {
                // The session lost shell permission: retire the warm server
                // so it cannot be used for this or any later edit.
                if let Some(removed) = self.remove_if_current(&key, &entry.server) {
                    retire_server(removed).await;
                }
                return None;
            }
            // A cancelled exchange or an intentional retirement poisoned
            // this entry: retire it and fall through to start a fresh
            // server instead of letting this edit accept the leftovers.
            // The flag is an atomic, so a busy server is checked too.
            if !entry.untrusted.load(Ordering::Acquire) {
                return Some(WarmHandle {
                    server: entry.server,
                    untrusted: entry.untrusted,
                    proc: entry.guard,
                });
            }
            if let Some(removed) = self.remove_if_current(&key, &entry.server) {
                retire_server(removed).await;
            }
        }
        let command = self.resolve_command(language, &root)?;
        if !authorize(&command.program, &command.args) {
            return None;
        }
        let Some(mut server) = LspServer::start(command.clone(), root, language).await else {
            self.failed
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(key);
            return None;
        };
        server.diagnostics_timeout = self.diagnostics_timeout;
        let guard = server.guard.clone();
        let untrusted = Arc::clone(&server.untrusted);
        let server = Arc::new(AsyncMutex::new(server));
        let mut existing_race = None;
        let evicted = {
            let mut servers = self
                .servers
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if self.shutdown.load(Ordering::Acquire) {
                drop(servers);
                guard.kill();
                return None;
            }
            if let Some(existing) = servers.get(&key) {
                let authorized = authorize(&existing.command.program, &existing.command.args)
                    && !existing.untrusted.load(Ordering::Acquire);
                let existing_handle = WarmHandle {
                    server: existing.server.clone(),
                    untrusted: existing.untrusted.clone(),
                    proc: existing.guard.clone(),
                };
                let stale = if authorized {
                    None
                } else {
                    servers.remove(&key)
                };
                existing_race = Some((authorized, existing_handle, stale));
                None
            } else {
                servers.insert(
                    key,
                    ServerEntry {
                        server: server.clone(),
                        guard: Arc::clone(&guard),
                        command,
                        untrusted: Arc::clone(&untrusted),
                    },
                )
            }
        };
        if let Some((authorized, existing_handle, stale)) = existing_race {
            guard.kill();
            if let Some(stale) = stale {
                retire_server(stale).await;
            }
            return authorized.then_some(existing_handle);
        }
        if let Some(evicted) = evicted {
            retire_server(evicted).await;
        }
        Some(WarmHandle {
            server,
            untrusted,
            proc: guard,
        })
    }

    fn remove_if_current(
        &self,
        key: &ServerKey,
        server: &Arc<AsyncMutex<LspServer>>,
    ) -> Option<ServerEntry> {
        let mut servers = self
            .servers
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let ours = servers
            .entries
            .get(key)
            .is_some_and(|entry| Arc::ptr_eq(&entry.server, server));
        if ours { servers.remove(key) } else { None }
    }

    /// Remove `server` from the warm map and mark its key as failed, but
    /// only while the map still holds that very server. An in-flight request
    /// whose server was evicted from the LRU (and possibly replaced under the
    /// same key by a newer request) while the request was running must
    /// neither evict the replacement nor poison the key: this failure says
    /// nothing about the newer server.
    fn forget_failed_server(&self, key: &ServerKey, server: &Arc<AsyncMutex<LspServer>>) {
        if self.remove_if_current(key, server).is_some() {
            self.failed
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(key.clone());
        }
    }

    /// Notify the warm server for `path` and return a bounded, concise
    /// diagnostic summary. Always returns `None` on unsupported files,
    /// disabled managers, binary absence, denied authorization, protocol
    /// failures, or timeouts.
    ///
    /// `authorize` is called with the resolved server program and arguments
    /// before a server is started or reused; when it returns `false`, any warm
    /// server for this key is terminated and no diagnostics are reported.
    pub async fn diagnostics_after_edit<F>(
        &self,
        workspace_root: &Path,
        path: &Path,
        authorize: F,
    ) -> Option<String>
    where
        F: Fn(&str, &[String]) -> bool,
    {
        if !self.is_enabled() {
            return None;
        }
        let language = LspLanguage::from_path(path)?;
        if !path.is_file() {
            return None;
        }
        let root =
            std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        // One retry after an `Untrusted` hit: the poisoned or retired warm
        // entry is torn down and this edit then runs against a fresh
        // server, so a caller that queued behind a cancellation or an
        // intended retirement still gets diagnostics for its own edit.
        let mut fresh_try = true;
        loop {
            let handle = self
                .get_or_start(language, root.clone(), &authorize)
                .await?;
            let mut guard = handle.server.lock().await;
            // Declared after the async lock guard so a cancellation drops
            // this first: the poison lands and the process dies while the
            // cancelled task still holds the lock permit, so the next
            // holder can only ever see the poisoned state.
            let mut exchange = ExchangeGuard {
                untrusted: Some(Arc::clone(&handle.untrusted)),
                proc: Some(Arc::clone(&handle.proc)),
            };
            let outcome = guard.diagnostics(&root, &path).await;
            exchange.untrusted = None;
            exchange.proc = None;
            let key = ServerKey {
                language,
                root: root.clone(),
            };
            match outcome {
                Ok(result) => {
                    if guard.unversioned_result {
                        // The result came from an unversioned publication;
                        // leftovers for the same edit would pass the next
                        // one's checks, so retire the server but keep the
                        // result. Poison and removal happen while the
                        // server lock is still held: no queued caller can
                        // take this entry between the decision and its
                        // effects.
                        handle.untrusted.store(true, Ordering::Release);
                        guard.shutdown();
                        let removed = self.remove_if_current(&key, &handle.server);
                        drop(guard);
                        if let Some(removed) = removed {
                            retire_server(removed).await;
                        }
                    }
                    return result;
                }
                Err(DiagnosticsError::TimedOut) => {
                    handle.untrusted.store(true, Ordering::Release);
                    guard.shutdown();
                    let removed = self.remove_if_current(&key, &handle.server);
                    drop(guard);
                    if let Some(removed) = removed {
                        retire_server(removed).await;
                    }
                    return None;
                }
                Err(DiagnosticsError::Failed) => {
                    handle.untrusted.store(true, Ordering::Release);
                    guard.shutdown();
                    self.forget_failed_server(&key, &handle.server);
                    drop(guard);
                    return None;
                }
                Err(DiagnosticsError::Untrusted) => {
                    // Someone cancelled or retired this server while the
                    // handle was in flight: tear the entry down and retry
                    // on a fresh server once.
                    drop(guard);
                    let removed = self.remove_if_current(&key, &handle.server);
                    if let Some(removed) = removed {
                        retire_server(removed).await;
                    }
                    drop(handle);
                    if fresh_try {
                        fresh_try = false;
                        continue;
                    }
                    return None;
                }
            }
        }
    }

    /// Terminate every warm language server process tree immediately.
    pub async fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
        let entries: Vec<ServerEntry> = {
            let mut servers = self
                .servers
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            servers.drain()
        };
        for entry in &entries {
            entry.guard.kill();
        }
        for entry in entries {
            if let Ok(mut server) = entry.server.try_lock() {
                server.shutdown();
            }
        }
        self.failed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }
}

impl Drop for LspManager {
    fn drop(&mut self) {
        let servers = self
            .servers
            .get_mut()
            .unwrap_or_else(|error| error.into_inner());
        for entry in servers.drain() {
            entry.guard.kill();
        }
    }
}

fn resolve_program(program: &str, workspace_root: &Path) -> Option<PathBuf> {
    resolve_program_in(program, workspace_root, std::env::var_os("PATH").as_deref())
}

fn resolve_program_in(
    program: &str,
    workspace_root: &Path,
    path_var: Option<&OsStr>,
) -> Option<PathBuf> {
    let path = Path::new(program);
    if program.contains('/') || program.contains('\\') {
        // An explicit path must be absolute: a relative path would resolve
        // against the child's current directory, i.e. the workspace itself.
        if path.is_absolute() && is_executable_file(path) {
            Some(path.to_path_buf())
        } else {
            None
        }
    } else {
        let paths = path_var?;
        for directory in std::env::split_paths(paths) {
            // The child runs with the workspace as its directory, so empty
            // or relative PATH entries could resolve into the (untrusted)
            // repository. Accept absolute PATH directories only.
            if !directory.is_absolute() {
                continue;
            }
            let candidate = directory.join(program);
            if is_executable_file(&candidate) && !within_workspace(&candidate, workspace_root) {
                return Some(candidate);
            }
            #[cfg(windows)]
            if path.extension().is_none() {
                let extensions = std::env::var_os("PATHEXT")
                    .map(|value| value.to_string_lossy().into_owned())
                    .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_string());
                for extension in extensions.split(';') {
                    let extension = extension.trim_start_matches('.');
                    if extension.is_empty() {
                        continue;
                    }
                    let candidate = directory.join(format!("{program}.{extension}"));
                    if candidate.is_file() && !within_workspace(&candidate, workspace_root) {
                        return Some(candidate);
                    }
                }
            }
        }
        None
    }
}

/// True when `candidate` resolves to a location inside `workspace_root`, so
/// a repository can never supply the language server binary through PATH.
fn within_workspace(candidate: &Path, workspace_root: &Path) -> bool {
    let root =
        std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    let resolved = std::fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
    resolved.starts_with(&root)
}

/// Keep only `PATH` directories the hardened resolver would trust: absolute
/// and outside the workspace. The child runs with the workspace as its
/// directory, so forwarding `PATH` verbatim would let the server's own
/// lookups (for example `/usr/bin/env node` in a wrapper script) resolve a
/// repository-supplied program through a relative or workspace entry.
fn sanitize_path_for_child(path_var: Option<&OsStr>, workspace_root: &Path) -> Option<OsString> {
    let trusted: Vec<PathBuf> = std::env::split_paths(path_var?)
        .filter(|directory| directory.is_absolute() && !within_workspace(directory, workspace_root))
        .collect();
    if trusted.is_empty() {
        return None;
    }
    std::env::join_paths(trusted).ok()
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow_all(_: &str, _: &[String]) -> bool {
        true
    }

    #[tokio::test]
    async fn disabled_and_missing_binary_managers_are_noops() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");

        let disabled = LspManager::disabled();
        assert!(
            disabled
                .diagnostics_after_edit(dir.path(), &file, allow_all)
                .await
                .is_none()
        );

        let missing = LspManager::new().with_command(
            LspLanguage::Rust,
            "fcode-missing-lsp-binary-for-test",
            Vec::<String>::new(),
        );
        assert!(
            missing
                .diagnostics_after_edit(dir.path(), &file, allow_all)
                .await
                .is_none()
        );
        missing.shutdown().await;
    }

    #[cfg(unix)]
    fn process_alive(pid: u32) -> bool {
        #[cfg(target_os = "linux")]
        {
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                return false;
            };
            let Some((_, rest)) = stat.rsplit_once(')') else {
                return true;
            };
            let state = rest.split_whitespace().next().unwrap_or("");
            !matches!(state, "Z" | "X")
        }
        #[cfg(not(target_os = "linux"))]
        {
            std::process::Command::new("kill")
                .arg("-0")
                .arg(pid.to_string())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|status| status.success())
                .unwrap_or(false)
        }
    }

    #[cfg(unix)]
    const MOCK_LSP_SCRIPT: &str = r#"#!/bin/sh
pidfile="$1"
logfile="$2"
sleep 300 &
grandchild=$!
printf '%s\n%s\n' "$$" "$grandchild" > "$pidfile"
printf 'start %s %s\n' "$$" "$(pwd -P)" >> "$logfile"
trap 'kill "$grandchild" 2>/dev/null' 0
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
send_diag() {
  uri="$1"
  ver="$2"
  body="{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"version\":$ver,\"diagnostics\":[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":1}},\"severity\":1,\"source\":\"mock-lsp\",\"message\":\"mock diagnostic: unused value\"}]}}"
  send_frame "$body"
}
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') continue ;;
    *) continue ;;
  esac
  IFS= read -r blank || exit 0
  blank=${blank%"$cr"}
  while [ -n "$blank" ]; do
    IFS= read -r blank || exit 0
    blank=${blank%"$cr"}
  done
  body=$(dd bs=1 count="$len" 2>/dev/null)
  case "$body" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}"
      ;;
    *'"method":"textDocument/didOpen"'*)
      printf 'didOpen\n' >> "$logfile"
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      ver=$(printf '%s' "$body" | sed -n 's/.*"version":\([0-9][0-9]*\).*/\1/p')
      send_diag "$uri" "$ver"
      ;;
    *'"method":"textDocument/didChange"'*)
      printf 'didChange\n' >> "$logfile"
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      ver=$(printf '%s' "$body" | sed -n 's/.*"version":\([0-9][0-9]*\).*/\1/p')
      send_diag "$uri" "$ver"
      ;;
    *'"method":"textDocument/didClose"'*)
      printf 'didClose\n' >> "$logfile"
      ;;
    *'"method":"shutdown"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":null}"
      ;;
    *'"method":"exit"'*)
      exit 0
      ;;
    *) ;;
  esac
done
"#;

    #[cfg(unix)]
    const MOCK_LSP_EXIT_SCRIPT: &str = r#"#!/bin/sh
pidfile="$1"
sleep 300 &
grandchild=$!
printf '%s\n%s\n' "$$" "$grandchild" > "$pidfile"
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') continue ;;
    *) continue ;;
  esac
  IFS= read -r blank || exit 0
  blank=${blank%"$cr"}
  while [ -n "$blank" ]; do
    IFS= read -r blank || exit 0
    blank=${blank%"$cr"}
  done
  body=$(dd bs=1 count="$len" 2>/dev/null)
  case "$body" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}"
      ;;
    *'"method":"initialized"'*)
      exit 0
      ;;
    *) ;;
  esac
done
"#;

    #[cfg(unix)]
    const MOCK_LSP_DELAYED_SCRIPT: &str = r#"#!/bin/sh
counter="$1"
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
send_diag() {
  uri="$1"
  message="$2"
  body="{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"diagnostics\":[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":1}},\"severity\":1,\"message\":\"$message\"}]}}"
  send_frame "$body"
}
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') continue ;;
    *) continue ;;
  esac
  IFS= read -r blank || exit 0
  blank=${blank%"$cr"}
  while [ -n "$blank" ]; do
    IFS= read -r blank || exit 0
    blank=${blank%"$cr"}
  done
  body=$(dd bs=1 count="$len" 2>/dev/null)
  case "$body" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}"
      ;;
    *'"method":"textDocument/didOpen"'*)
      count=$(cat "$counter" 2>/dev/null || printf 0)
      count=$((count + 1))
      printf '%s' "$count" > "$counter"
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      if [ "$count" -eq 1 ]; then
        sleep 3
        send_diag "$uri" "stale diagnostic"
      else
        send_diag "$uri" "fresh diagnostic"
      fi
      ;;
    *'"method":"textDocument/didChange"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      send_diag "$uri" "stale diagnostic"
      ;;
    *) ;;
  esac
done
"#;

    #[cfg(unix)]
    const MOCK_LSP_SANDBOX_SCRIPT: &str = r#"#!/bin/sh
outside="$1"
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') continue ;;
    *) continue ;;
  esac
  IFS= read -r blank || exit 0
  blank=${blank%"$cr"}
  while [ -n "$blank" ]; do
    IFS= read -r blank || exit 0
    blank=${blank%"$cr"}
  done
  body=$(dd bs=1 count="$len" 2>/dev/null)
  case "$body" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}"
      ;;
    *'"method":"textDocument/didOpen"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      if printf 'escaped' > "$outside" 2>/dev/null; then
        message="escaped sandbox"
      else
        message="sandbox blocked write"
      fi
      send_frame "{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"diagnostics\":[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":1}},\"severity\":1,\"message\":\"$message\"}]}}"
      ;;
    *) ;;
  esac
done
"#;

    #[cfg(unix)]
    fn write_mock_script(dir: &Path, name: &str, script: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script_path = dir.join(name);
        std::fs::write(&script_path, script).expect("write mock script");
        let mut permissions = std::fs::metadata(&script_path)
            .expect("script metadata")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&script_path, permissions).expect("chmod script");
        script_path
    }

    #[cfg(unix)]
    async fn start_mock_server(script: &Path, args: &[String], root: PathBuf) -> LspServer {
        let command = ServerCommand {
            program: script.to_string_lossy().into_owned(),
            args: args.to_vec(),
        };
        LspServer::start(command, root, LspLanguage::Rust)
            .await
            .expect("mock server starts")
    }

    /// Whether the `run_command` OS sandbox is available on this host. Every
    /// test that starts a server shares this gate because servers run only
    /// through the sandbox helper. A Linux host without Landlock must show
    /// the documented fail-safe no-op instead of a started server; on CI the
    /// sandbox must exist, so a test may never skip silently there.
    #[cfg(unix)]
    fn sandbox_available() -> bool {
        #[cfg(target_os = "linux")]
        {
            if fcode_tools::landlock_supported() {
                return true;
            }
            assert!(
                std::env::var_os("CI").is_none(),
                "CI on Linux must provide Landlock: the LSP sandbox tests may not skip"
            );
            false
        }
        #[cfg(not(target_os = "linux"))]
        {
            true
        }
    }

    /// Without the sandbox, `LspServer::start` must refuse to spawn and edits
    /// must proceed without diagnostics. Used by every gated test on hosts
    /// that lack the sandbox (which `sandbox_available` guarantees is never
    /// CI).
    #[cfg(unix)]
    async fn assert_no_server_without_sandbox(script: &Path, args: &[String], root: &Path) {
        let command = ServerCommand {
            program: script.to_string_lossy().into_owned(),
            args: args.to_vec(),
        };
        assert!(
            LspServer::start(command, root.to_path_buf(), LspLanguage::Rust)
                .await
                .is_none(),
            "without the command sandbox no server may start"
        );
        let manager = LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            args.to_vec(),
        );
        let probe = root.join("no-sandbox-probe.rs");
        std::fs::write(&probe, "fn main() {}\n").expect("probe file");
        assert!(
            manager
                .diagnostics_after_edit(root, &probe, allow_all)
                .await
                .is_none(),
            "without the command sandbox the edit must proceed with no diagnostics"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn mock_lsp_injects_diagnostics_and_reaps_process_group() {
        use fcode_core::{ToolDispatcher, ToolInvocation};
        use fcode_protocol::{SessionId, ToolCallId, TurnId};

        let dir = tempfile::tempdir().expect("tempdir");
        let script = write_mock_script(dir.path(), "cargo", MOCK_LSP_SCRIPT);
        let pidfile = dir.path().join("mock.pid");
        let logfile = dir.path().join("mock.log");
        if !sandbox_available() {
            assert_no_server_without_sandbox(
                &script,
                &[
                    pidfile.to_string_lossy().into_owned(),
                    logfile.to_string_lossy().into_owned(),
                ],
                dir.path(),
            )
            .await;
            return;
        }

        let manager = Arc::new(LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            vec![
                pidfile.to_string_lossy().into_owned(),
                logfile.to_string_lossy().into_owned(),
            ],
        ));
        let dispatcher = crate::dispatcher::WorkspaceDispatcher::new().with_lsp(manager.clone());
        let session = SessionId::new();
        let invocation = |content: &str| ToolInvocation {
            session_id: session,
            cwd: dir.path().to_path_buf(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: json!({"path": "main.rs", "content": content}),
            approved_by_user: false,
        };

        let first = dispatcher
            .dispatch(invocation("fn main() { let unused = 1; }\n"))
            .await
            .expect("first write");
        assert!(first.contains("[lsp]"), "{first}");
        assert!(first.contains("main.rs:1:1: error:"), "{first}");
        assert!(first.contains("mock diagnostic: unused value"), "{first}");

        let second = dispatcher
            .dispatch(invocation("fn main() { let other = 2; }\n"))
            .await
            .expect("second write");
        assert!(second.contains("mock diagnostic: unused value"), "{second}");

        let log = std::fs::read_to_string(&logfile).expect("mock log");
        assert!(log.lines().any(|line| line == "didOpen"), "{log}");
        assert!(log.lines().any(|line| line == "didChange"), "{log}");

        let pids = std::fs::read_to_string(&pidfile).expect("pidfile");
        let pids: Vec<u32> = pids
            .lines()
            .filter_map(|line| line.trim().parse::<u32>().ok())
            .collect();
        assert_eq!(pids.len(), 2, "expected server and grandchild pids");
        let (server_pid, grandchild_pid) = (pids[0], pids[1]);
        assert!(process_alive(server_pid), "mock server should be warm");
        assert!(
            process_alive(grandchild_pid),
            "mock grandchild should be alive before teardown"
        );

        manager.shutdown().await;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while (process_alive(server_pid) || process_alive(grandchild_pid))
            && std::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!process_alive(server_pid), "mock LSP server leaked");
        assert!(
            !process_alive(grandchild_pid),
            "mock LSP grandchild leaked after teardown"
        );
        drop(dispatcher);
    }

    #[test]
    fn format_diagnostics_strips_control_characters_from_server_output() {
        let workspace = Path::new("/ws");
        let path = Path::new("/ws/a\u{1b}b.rs");
        let diagnostics = vec![json!({
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
            "severity": 1,
            "message": "expected }\u{1b}[2;31m got token\u{7}"
        })];
        let out = format_diagnostics(workspace, path, &diagnostics).expect("formatted");
        assert!(
            out.chars().all(|c| !c.is_control() || c == '\n'),
            "control characters must not survive into tool output: {out:?}"
        );
        assert!(out.contains("got token"), "{out}");
    }

    #[test]
    fn rust_analyzer_settings_disable_repository_code_execution() {
        let config = rust_analyzer_config();
        assert_eq!(config["cargo"]["buildScripts"]["enable"], json!(false));
        assert_eq!(config["procMacro"]["enable"], json!(false));
        assert_eq!(config["checkOnSave"], json!(false));
        assert_eq!(
            initialization_options(LspLanguage::Rust),
            Some(config.clone())
        );
        assert_eq!(initialization_options(LspLanguage::TypeScript), None);
        assert_eq!(
            configuration_value(LspLanguage::Rust, Some("rust-analyzer")),
            config
        );
        assert_eq!(
            configuration_value(LspLanguage::Rust, Some("other")),
            Value::Null
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lsp_requires_unprompted_shell_permission_and_retires_warm_server() {
        use crate::dispatcher::WorkspaceDispatcher;
        use crate::permission::{PermissionMode, PermissionRegistry};
        use fcode_core::{ToolDispatcher, ToolInvocation};
        use fcode_protocol::{SessionId, ToolCallId, TurnId};

        let workspace = tempfile::tempdir().expect("workspace");
        let script = write_mock_script(workspace.path(), "cargo", MOCK_LSP_SCRIPT);
        let pidfile = workspace.path().join("mock.pid");
        let logfile = workspace.path().join("mock.log");
        if !sandbox_available() {
            assert_no_server_without_sandbox(
                &script,
                &[
                    pidfile.to_string_lossy().into_owned(),
                    logfile.to_string_lossy().into_owned(),
                ],
                workspace.path(),
            )
            .await;
            return;
        }
        let manager = Arc::new(LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            vec![
                pidfile.to_string_lossy().into_owned(),
                logfile.to_string_lossy().into_owned(),
            ],
        ));
        let permissions = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        let dispatcher = WorkspaceDispatcher::new()
            .with_permissions(Arc::clone(&permissions))
            .with_lsp(Arc::clone(&manager));
        let invocation = |content: &str| ToolInvocation {
            session_id: session,
            cwd: workspace.path().to_path_buf(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: json!({"path": "main.rs", "content": content}),
            approved_by_user: false,
        };

        for mode in [PermissionMode::Ask, PermissionMode::AutoEdit] {
            permissions.set(session, mode);
            let output = dispatcher
                .dispatch(invocation("fn main() { let unused = 1; }\n"))
                .await
                .expect("write still allowed");
            assert!(!output.contains("[lsp]"), "{mode:?}: {output}");
            assert!(
                !output.to_ascii_lowercase().contains("no problems"),
                "{mode:?}: {output}"
            );
            assert!(
                !pidfile.exists() && !logfile.exists(),
                "{mode:?}: server must not start without prompt-free shell permission"
            );
        }

        permissions.set(session, PermissionMode::SwarmAuto);
        let output = dispatcher
            .dispatch(invocation("fn main() { let unused = 1; }\n"))
            .await
            .expect("write with diagnostics");
        assert!(output.contains("[lsp]"), "{output}");
        let first_pids = std::fs::read_to_string(&pidfile).expect("pidfile");
        let first_server_pid: u32 = first_pids
            .lines()
            .next()
            .and_then(|line| line.trim().parse().ok())
            .expect("first server pid");
        assert!(process_alive(first_server_pid));

        permissions.set(session, PermissionMode::AutoEdit);
        let output = dispatcher
            .dispatch(invocation("fn main() { let other = 2; }\n"))
            .await
            .expect("write after permission loss");
        assert!(!output.contains("[lsp]"), "{output}");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while process_alive(first_server_pid) && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            !process_alive(first_server_pid),
            "warm server must be retired after shell permission is gone"
        );

        permissions.set(session, PermissionMode::SwarmAuto);
        let output = dispatcher
            .dispatch(invocation("fn main() { let third = 3; }\n"))
            .await
            .expect("write after permission restored");
        assert!(output.contains("[lsp]"), "{output}");
        let second_pids = std::fs::read_to_string(&pidfile).expect("pidfile");
        let second_server_pid: u32 = second_pids
            .lines()
            .next()
            .and_then(|line| line.trim().parse().ok())
            .expect("second server pid");
        assert_ne!(
            first_server_pid, second_server_pid,
            "a fresh server must be started after permission returns"
        );
        let log = std::fs::read_to_string(&logfile).expect("log");
        assert_eq!(
            log.lines().filter(|line| *line == "didOpen").count(),
            2,
            "{log}"
        );
        manager.shutdown().await;
        drop(dispatcher);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lsp_does_not_start_when_shell_is_disabled() {
        use crate::dispatcher::WorkspaceDispatcher;
        use crate::permission::{PermissionMode, PermissionRegistry};
        use fcode_core::{ToolDispatcher, ToolInvocation};
        use fcode_protocol::{SessionId, ToolCallId, TurnId};

        let workspace = tempfile::tempdir().expect("workspace");
        let script = write_mock_script(workspace.path(), "cargo", MOCK_LSP_SCRIPT);
        let pidfile = workspace.path().join("mock.pid");
        let logfile = workspace.path().join("mock.log");
        let manager = Arc::new(LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            vec![
                pidfile.to_string_lossy().into_owned(),
                logfile.to_string_lossy().into_owned(),
            ],
        ));
        let permissions = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        permissions.set(session, PermissionMode::SwarmAuto);
        let dispatcher = WorkspaceDispatcher::new()
            .with_permissions(permissions)
            .without_shell()
            .with_lsp(Arc::clone(&manager));
        let output = dispatcher
            .dispatch(ToolInvocation {
                session_id: session,
                cwd: workspace.path().to_path_buf(),
                bound_cwd: None,
                turn_id: TurnId::new(),
                call_id: ToolCallId::new(),
                tool: "write_file".to_string(),
                arguments: json!({"path": "main.rs", "content": "fn main() {}\n"}),
                approved_by_user: false,
            })
            .await
            .expect("write");
        assert!(!output.contains("[lsp]"), "{output}");
        assert!(!pidfile.exists() && !logfile.exists());
        manager.shutdown().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lsp_server_runs_inside_command_sandbox() {
        use crate::dispatcher::WorkspaceDispatcher;
        use crate::permission::{PermissionMode, PermissionRegistry};
        use fcode_core::{ToolDispatcher, ToolInvocation};
        use fcode_protocol::{SessionId, ToolCallId, TurnId};

        let workspace = tempfile::tempdir().expect("workspace");
        let outside = tempfile::tempdir().expect("outside");
        let outside_file = outside.path().join("escape.txt");
        let script = write_mock_script(workspace.path(), "cargo", MOCK_LSP_SANDBOX_SCRIPT);
        if !sandbox_available() {
            assert_no_server_without_sandbox(
                &script,
                &[outside_file.to_string_lossy().into_owned()],
                workspace.path(),
            )
            .await;
            return;
        }
        let manager = Arc::new(LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            vec![outside_file.to_string_lossy().into_owned()],
        ));
        let permissions = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        permissions.set(session, PermissionMode::SwarmAuto);
        let dispatcher = WorkspaceDispatcher::new()
            .with_permissions(permissions)
            .with_lsp(Arc::clone(&manager));
        let output = dispatcher
            .dispatch(ToolInvocation {
                session_id: session,
                cwd: workspace.path().to_path_buf(),
                bound_cwd: None,
                turn_id: TurnId::new(),
                call_id: ToolCallId::new(),
                tool: "write_file".to_string(),
                arguments: json!({"path": "main.rs", "content": "fn main() {}\n"}),
                approved_by_user: false,
            })
            .await
            .expect("write");
        assert!(output.contains("sandbox blocked write"), "{output}");
        assert!(
            !outside_file.exists(),
            "language server escaped the command sandbox"
        );
        manager.shutdown().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn exiting_server_kills_remaining_process_group() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = write_mock_script(dir.path(), "exit_lsp.sh", MOCK_LSP_EXIT_SCRIPT);
        let pidfile = dir.path().join("mock.pid");
        if !sandbox_available() {
            assert_no_server_without_sandbox(
                &script,
                &[pidfile.to_string_lossy().into_owned()],
                dir.path(),
            )
            .await;
            return;
        }
        let mut server = start_mock_server(
            &script,
            &[pidfile.to_string_lossy().into_owned()],
            dir.path().to_path_buf(),
        )
        .await;
        let pids = std::fs::read_to_string(&pidfile).expect("pidfile");
        let pids: Vec<u32> = pids
            .lines()
            .filter_map(|line| line.trim().parse::<u32>().ok())
            .collect();
        assert_eq!(pids.len(), 2, "expected server and grandchild pids");
        let grandchild_pid = pids[1];
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while process_alive(grandchild_pid) && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            !process_alive(grandchild_pid),
            "grandchild of an exited leader leaked"
        );
        server.shutdown();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn timed_out_unversioned_publication_is_not_given_to_next_edit() {
        let root = tempfile::tempdir().expect("root");
        let script = write_mock_script(root.path(), "delayed_lsp.sh", MOCK_LSP_DELAYED_SCRIPT);
        let counter = root.path().join("counter");
        if !sandbox_available() {
            assert_no_server_without_sandbox(
                &script,
                &[counter.to_string_lossy().into_owned()],
                root.path(),
            )
            .await;
            return;
        }
        let file = root.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");
        // The production timeout, not a shrunken one: this window is the
        // fresh server's entire budget to spawn, initialize and publish,
        // which a loaded CI runner can spend past a hand-shrunk 150ms.
        // The mock's late publication is held back correspondingly, so the
        // first edit still times out in front of it.
        let manager = LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            vec![counter.to_string_lossy().into_owned()],
        );
        let first = manager
            .diagnostics_after_edit(root.path(), &file, allow_all)
            .await;
        assert!(first.is_none(), "first edit timed out: {first:?}");
        let second = manager
            .diagnostics_after_edit(root.path(), &file, allow_all)
            .await;
        let second = second.expect("fresh server should report diagnostics");
        assert!(second.contains("fresh diagnostic"), "{second}");
        assert!(!second.contains("stale diagnostic"), "{second}");
        let count = std::fs::read_to_string(&counter).expect("counter");
        assert_eq!(
            count.trim(),
            "2",
            "a late unversioned publication must not be attributed to the next edit"
        );
        manager.shutdown().await;
    }

    #[cfg(unix)]
    const MOCK_LSP_VERSION_SCRIPT: &str = r#"#!/bin/sh
marker="$1"
release="$2"
sent="$3"
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
send_diag() {
  uri="$1"
  ver="$2"
  message="$3"
  body="{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"version\":$ver,\"diagnostics\":[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":1}},\"severity\":1,\"message\":\"$message\"}]}}"
  send_frame "$body"
}
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') continue ;;
    *) continue ;;
  esac
  IFS= read -r blank || exit 0
  blank=${blank%"$cr"}
  while [ -n "$blank" ]; do
    IFS= read -r blank || exit 0
    blank=${blank%"$cr"}
  done
  body=$(dd bs=1 count="$len" 2>/dev/null)
  case "$body" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}"
      ;;
    *'"method":"textDocument/didOpen"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      ver=$(printf '%s' "$body" | sed -n 's/.*"version":\([0-9][0-9]*\).*/\1/p')
      case "$uri" in
        *target.rs*)
          n=$(cat "$marker" 2>/dev/null || printf 0)
          printf '%s' "$((n + 1))" > "$marker"
          if [ "$n" -eq 0 ]; then
            send_diag "$uri" "$ver" "target-fresh"
            ( while [ ! -e "$release" ]; do sleep 0.05; done
              send_diag "$uri" "$ver" "late-pub"
              printf done > "$sent" ) &
          else
            send_diag "$uri" "$ver" "target-reopened"
          fi
          ;;
        *) send_diag "$uri" "$ver" "ack" ;;
      esac
      ;;
    *) ;;
  esac
done
"#;

    #[cfg(unix)]
    const MOCK_LSP_BADPUB_SCRIPT: &str = r#"#!/bin/sh
mode="$1"
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') continue ;;
    *) continue ;;
  esac
  IFS= read -r blank || exit 0
  blank=${blank%"$cr"}
  while [ -n "$blank" ]; do
    IFS= read -r blank || exit 0
    blank=${blank%"$cr"}
  done
  body=$(dd bs=1 count="$len" 2>/dev/null)
  case "$body" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}"
      ;;
    *'"method":"textDocument/didOpen"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      case "$mode" in
        null)
          out="{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"diagnostics\":null}}"
          ;;
        missing)
          out="{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\"}}"
          ;;
        *)
          out="{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"diagnostics\":[]}}"
          ;;
      esac
      send_frame "$out"
      ;;
    *) ;;
  esac
done
"#;

    #[cfg(unix)]
    #[tokio::test]
    async fn reopened_document_versions_never_repeat_after_eviction() {
        let root = tempfile::tempdir().expect("root");
        let script = write_mock_script(root.path(), "version_lsp.sh", MOCK_LSP_VERSION_SCRIPT);
        let marker = root.path().join("marker");
        let release = root.path().join("release");
        let sent = root.path().join("sent");
        let args = vec![
            marker.to_string_lossy().into_owned(),
            release.to_string_lossy().into_owned(),
            sent.to_string_lossy().into_owned(),
        ];
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &args, root.path()).await;
            return;
        }
        let manager = LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            args,
        );
        let target = root.path().join("target.rs");
        std::fs::write(&target, "fn main() {}\n").expect("write");
        let first = manager
            .diagnostics_after_edit(root.path(), &target, allow_all)
            .await
            .expect("first open reports");
        assert!(first.contains("target-fresh"), "{first}");
        // Evict `target.rs` from the open-document LRU with fresh documents.
        for index in 0..MAX_OPEN_DOCUMENTS {
            let filler = root.path().join(format!("f{index}.rs"));
            std::fs::write(&filler, "fn main() {}\n").expect("write");
            let ack = manager
                .diagnostics_after_edit(root.path(), &filler, allow_all)
                .await
                .expect("filler edit reports");
            assert!(ack.contains("ack"), "filler {index}: {ack}");
        }
        // Release the delayed publication only now, after every filler
        // finished: no filler can consume it, and the reopen faces it in
        // the queue for certain. The `sent` marker confirms the mock wrote
        // it to the shared stdout pipe before the reopen sends its own
        // bytes, and the pipe is FIFO, so the client reads `late-pub`
        // first.
        std::fs::write(&release, "go\n").expect("release");
        let sent_deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !sent.exists() && std::time::Instant::now() < sent_deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            sent.exists(),
            "the mock never released the delayed publication"
        );
        let reopened = manager
            .diagnostics_after_edit(root.path(), &target, allow_all)
            .await
            .expect("reopened edit reports");
        assert!(reopened.contains("target-reopened"), "{reopened}");
        assert!(
            !reopened.contains("late-pub"),
            "a publication for the earlier open was attributed to the reopened document: {reopened}"
        );
        manager.shutdown().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn malformed_diagnostics_field_fails_the_server() {
        let root = tempfile::tempdir().expect("root");
        let file = root.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");
        for mode in ["null", "missing", "empty"] {
            let script = write_mock_script(
                root.path(),
                &format!("bad_{mode}_lsp.sh"),
                MOCK_LSP_BADPUB_SCRIPT,
            );
            let args = vec![mode.to_string()];
            if !sandbox_available() {
                assert_no_server_without_sandbox(&script, &args, root.path()).await;
                return;
            }
            let mut server = start_mock_server(&script, &args, root.path().to_path_buf()).await;
            let result = server.diagnostics(root.path(), &file).await;
            server.shutdown();
            if mode == "empty" {
                assert!(
                    matches!(result, Ok(None)),
                    "an empty diagnostics array is a valid clean result, got {result:?}"
                );
            } else {
                assert_eq!(
                    result,
                    Err(DiagnosticsError::Failed),
                    "`diagnostics` {mode} must fail the server, never look clean"
                );
            }
        }
    }

    /// A spec-incomplete server: it publishes diagnostics without the
    /// optional `version` field and queues a second publication per edit.
    #[cfg(unix)]
    const MOCK_LSP_DOUBLE_SCRIPT: &str = r#"#!/bin/sh
counter="$1"
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
send_diag() {
  uri="$1"
  message="$2"
  body="{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"diagnostics\":[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":1}},\"severity\":1,\"message\":\"$message\"}]}}"
  send_frame "$body"
}
bump() {
  n=$(cat "$counter" 2>/dev/null || printf 0)
  n=$((n + 1))
  printf '%s' "$n" > "$counter"
  printf '%s' "$n"
}
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') continue ;;
    *) continue ;;
  esac
  IFS= read -r blank || exit 0
  blank=${blank%"$cr"}
  while [ -n "$blank" ]; do
    IFS= read -r blank || exit 0
    blank=${blank%"$cr"}
  done
  body=$(dd bs=1 count="$len" 2>/dev/null)
  case "$body" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}"
      ;;
    *'"method":"textDocument/didOpen"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      n=$(bump)
      send_diag "$uri" "srv${n}-first"
      send_diag "$uri" "srv${n}-second"
      ;;
    *'"method":"textDocument/didChange"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      n=$(bump)
      send_diag "$uri" "chg${n}-first"
      send_diag "$uri" "chg${n}-second"
      ;;
    *) ;;
  esac
done
"#;

    #[cfg(unix)]
    #[tokio::test]
    async fn unversioned_result_retires_the_server_before_reuse() {
        let root = tempfile::tempdir().expect("root");
        let script = write_mock_script(root.path(), "double_lsp.sh", MOCK_LSP_DOUBLE_SCRIPT);
        let counter = root.path().join("counter");
        let args = vec![counter.to_string_lossy().into_owned()];
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &args, root.path()).await;
            return;
        }
        let manager = LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            args,
        );
        let file = root.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");
        let first = manager
            .diagnostics_after_edit(root.path(), &file, allow_all)
            .await
            .expect("first edit reports");
        assert!(first.contains("srv1-first"), "{first}");
        // The first exchange left `srv1-second` in the queue. A reused
        // server would see the second edit as a didChange, but the leftover
        // unversioned publication for the first edit sits ahead of any new
        // answer and matches by URI, so the server must not be reused.
        let second = manager
            .diagnostics_after_edit(root.path(), &file, allow_all)
            .await
            .expect("second edit reports");
        assert!(
            !second.contains("-second"),
            "a leftover unversioned publication was attributed to the next edit: {second}"
        );
        assert!(
            second.contains("srv2-first"),
            "a fresh server must serve the second edit: {second}"
        );
        manager.shutdown().await;
    }

    /// A server whose publication for the first open arrives only 1.2
    /// seconds later, so the client can cancel in between.
    #[cfg(unix)]
    const MOCK_LSP_CANCEL_SCRIPT: &str = r#"#!/bin/sh
opens="$1"
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
send_diag() {
  uri="$1"
  message="$2"
  body="{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"diagnostics\":[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":1}},\"severity\":1,\"message\":\"$message\"}]}}"
  send_frame "$body"
}
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') continue ;;
    *) continue ;;
  esac
  IFS= read -r blank || exit 0
  blank=${blank%"$cr"}
  while [ -n "$blank" ]; do
    IFS= read -r blank || exit 0
    blank=${blank%"$cr"}
  done
  body=$(dd bs=1 count="$len" 2>/dev/null)
  case "$body" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}"
      ;;
    *'"method":"textDocument/didOpen"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      if [ -e "$opens" ]; then
        send_diag "$uri" "fresh-srv2"
      else
        printf 1 > "$opens"
        ( sleep 1.2
          send_diag "$uri" "cancelled-stale" ) &
      fi
      ;;
    *'"method":"textDocument/didChange"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      send_diag "$uri" "chg-late"
      ;;
    *) ;;
  esac
done
"#;

    #[cfg(unix)]
    #[tokio::test]
    async fn cancelled_diagnostics_exchange_retires_the_server() {
        let root = tempfile::tempdir().expect("root");
        let script = write_mock_script(root.path(), "cancel_lsp.sh", MOCK_LSP_CANCEL_SCRIPT);
        let opens = root.path().join("opens");
        let args = vec![opens.to_string_lossy().into_owned()];
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &args, root.path()).await;
            return;
        }
        let manager = LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            args,
        );
        let file = root.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");
        // Cancel the first exchange only after the mock confirms the
        // didOpen (server startup and initialization get all the time they
        // need), while the mock's publication - written 1.2 s after the
        // open - is still pending. This mirrors the engine dropping the
        // dispatch future when cancellation wins.
        cancel_exchange_after_opened(
            &opens,
            manager.diagnostics_after_edit(root.path(), &file, allow_all),
        )
        .await;
        // Let the delayed publication for the cancelled exchange arrive.
        tokio::time::sleep(Duration::from_millis(1600)).await;
        let second = manager
            .diagnostics_after_edit(root.path(), &file, allow_all)
            .await
            .expect("the next edit must still get diagnostics");
        assert!(
            !second.contains("cancelled-stale"),
            "the cancelled exchange's publication was reused: {second}"
        );
        assert!(
            second.contains("fresh-srv2"),
            "a fresh server must serve the next edit: {second}"
        );
        manager.shutdown().await;
    }

    /// Drives `exchange` until the mock confirms the didOpen through the
    /// `opens` marker file (giving server startup and initialization all
    /// the time they need), then drops the future to cancel it while the
    /// mock's delayed publication is still pending. Panics if the exchange
    /// completes before the didOpen, which would make cancellation
    /// meaningless.
    #[cfg(unix)]
    async fn cancel_exchange_after_opened<F>(opens: &std::path::Path, exchange: F)
    where
        F: std::future::Future<Output = Option<String>>,
    {
        tokio::pin!(exchange);
        let start = std::time::Instant::now();
        while !opens.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the mock never confirmed the didOpen"
            );
            tokio::select! {
                biased;
                result = exchange.as_mut() => {
                    panic!("exchange completed before the didOpen was confirmed: {result:?}");
                }
                () = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
        }
        // Returning drops the pinned future, which cancels the exchange
        // while the mock's delayed publication is still pending.
    }

    /// A server whose first open publishes only after a delay, so a second
    /// caller can queue on the server lock behind that exchange.
    #[cfg(unix)]
    const MOCK_LSP_RETIRE_SCRIPT: &str = r#"#!/bin/sh
opens="$1"
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
send_diag() {
  uri="$1"
  message="$2"
  body="{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"diagnostics\":[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":1}},\"severity\":1,\"message\":\"$message\"}]}}"
  send_frame "$body"
}
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') continue ;;
    *) continue ;;
  esac
  IFS= read -r blank || exit 0
  blank=${blank%"$cr"}
  while [ -n "$blank" ]; do
    IFS= read -r blank || exit 0
    blank=${blank%"$cr"}
  done
  body=$(dd bs=1 count="$len" 2>/dev/null)
  case "$body" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}"
      ;;
    *'"method":"textDocument/didOpen"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      if [ -e "$opens" ]; then
        n=$(( $(cat "$opens") + 1 ))
        printf '%s' "$n" > "$opens"
        send_diag "$uri" "fresh-${n}"
      else
        printf 1 > "$opens"
        ( sleep 0.5
          send_diag "$uri" "slow-first" ) &
      fi
      ;;
    *'"method":"textDocument/didChange"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      send_diag "$uri" "chg-late"
      ;;
    *) ;;
  esac
done
"#;

    #[cfg(unix)]
    #[tokio::test]
    async fn cancelled_exchange_with_queued_caller_serves_the_queued_edit() {
        let root = tempfile::tempdir().expect("root");
        let script = write_mock_script(root.path(), "cancel_lsp.sh", MOCK_LSP_CANCEL_SCRIPT);
        let opens = root.path().join("opens");
        let args = vec![opens.to_string_lossy().into_owned()];
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &args, root.path()).await;
            return;
        }
        let manager = Arc::new(LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            args,
        ));
        let file = root.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");
        let mut first = Box::pin(manager.diagnostics_after_edit(root.path(), &file, allow_all));
        // Drive the first exchange until the mock confirms the didOpen, so
        // cancellation always lands mid-exchange regardless of startup
        // time.
        let start = std::time::Instant::now();
        while !opens.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "mock never opened"
            );
            tokio::select! {
                biased;
                result = first.as_mut() => panic!("first edit finished early: {result:?}"),
                () = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
        }
        // Queue a second caller on the server lock while the first
        // exchange holds it: this models two dispatches that no workspace
        // lock serialized.
        let queued_manager = Arc::clone(&manager);
        let queued_root = root.path().to_path_buf();
        let queued_file = file.clone();
        let queued = tokio::spawn(async move {
            queued_manager
                .diagnostics_after_edit(&queued_root, &queued_file, allow_all)
                .await
        });
        tokio::time::sleep(Duration::from_millis(150)).await;
        // Cancel the first exchange while its publication is pending.
        drop(first);
        let result = tokio::time::timeout(Duration::from_secs(10), queued)
            .await
            .expect("queued task")
            .expect("queued task ran");
        let result = result.expect("the queued edit must still get diagnostics");
        assert!(
            !result.contains("cancelled-stale"),
            "the queued caller consumed the cancelled exchange's publication: {result}"
        );
        assert!(
            result.contains("fresh-srv2"),
            "the queued caller must get a fresh server, not the cancelled one: {result}"
        );
        manager.shutdown().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn queued_caller_after_unversioned_retirement_gets_fresh_server() {
        let root = tempfile::tempdir().expect("root");
        let script = write_mock_script(root.path(), "retire_lsp.sh", MOCK_LSP_RETIRE_SCRIPT);
        let opens = root.path().join("opens");
        let args = vec![opens.to_string_lossy().into_owned()];
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &args, root.path()).await;
            return;
        }
        let manager = Arc::new(LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            args,
        ));
        let file = root.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");
        // First exchange holds the lock while the mock sits on its
        // delayed unversioned publication; a second caller queues behind.
        let first = manager.diagnostics_after_edit(root.path(), &file, allow_all);
        tokio::pin!(first);
        let start = std::time::Instant::now();
        while !opens.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "mock never opened"
            );
            tokio::select! {
                biased;
                result = first.as_mut() => panic!("first edit finished early: {result:?}"),
                () = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
        }
        let queued_manager = Arc::clone(&manager);
        let queued_root = root.path().to_path_buf();
        let queued_file = file.clone();
        let queued = tokio::spawn(async move {
            queued_manager
                .diagnostics_after_edit(&queued_root, &queued_file, allow_all)
                .await
        });
        tokio::time::sleep(Duration::from_millis(150)).await;
        // The first exchange completes on an unversioned publication, so
        // its server must be retired - with the queued caller still
        // waiting - before anyone else can use it.
        let first = first.await.expect("first edit reports");
        assert!(first.contains("slow-first"), "{first}");
        let second = tokio::time::timeout(Duration::from_secs(10), queued)
            .await
            .expect("queued task")
            .expect("queued task ran");
        let second =
            second.expect("the queued edit must not lose its diagnostics to a retired server");
        assert!(
            !second.contains("chg-late") && !second.contains("slow-first"),
            "the queued edit was served by the retired server: {second}"
        );
        assert!(second.contains("fresh-2"), "{second}");
        // And the intentionally retired entry must not poison the key:
        // a later edit still gets diagnostics.
        let third = manager
            .diagnostics_after_edit(root.path(), &file, allow_all)
            .await
            .expect("a later edit must not be disabled by the retirement");
        assert!(third.contains("fresh-3"), "{third}");
        manager.shutdown().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lsp_permission_is_reread_after_the_workspace_lock_wait() {
        use crate::dispatcher::WorkspaceDispatcher;
        use crate::permission::{PermissionMode, PermissionRegistry};
        use crate::workspace_lock::WorkspaceLockRegistry;
        use fcode_core::{ToolDispatcher, ToolInvocation};
        use fcode_protocol::{SessionId, ToolCallId, TurnId};

        let workspace = tempfile::tempdir().expect("workspace");
        let script = write_mock_script(workspace.path(), "cargo", MOCK_LSP_SCRIPT);
        let pidfile = workspace.path().join("mock.pid");
        let logfile = workspace.path().join("mock.log");
        let args = vec![
            pidfile.to_string_lossy().into_owned(),
            logfile.to_string_lossy().into_owned(),
        ];
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &args, workspace.path()).await;
            return;
        }
        let manager = Arc::new(LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            args,
        ));
        let permissions = Arc::new(PermissionRegistry::new());
        let lock_dir = tempfile::tempdir().expect("lock dir");
        let locks = Arc::new(WorkspaceLockRegistry::with_config(
            lock_dir.path().to_path_buf(),
            Duration::from_secs(30),
        ));
        let session = SessionId::new();
        permissions.set(session, PermissionMode::SwarmAuto);
        let dispatcher = Arc::new(
            WorkspaceDispatcher::new()
                .with_permissions(Arc::clone(&permissions))
                .with_workspace_locks(Arc::clone(&locks))
                .with_lsp(Arc::clone(&manager)),
        );
        let invocation = |content: &str| ToolInvocation {
            session_id: session,
            cwd: workspace.path().to_path_buf(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: json!({"path": "main.rs", "content": content}),
            approved_by_user: false,
        };

        // Warm a server while the session still has prompt-free shell.
        let output = dispatcher
            .dispatch(invocation("fn main() {}\n"))
            .await
            .expect("warm edit with diagnostics");
        assert!(output.contains("[lsp]"), "{output}");
        let warm_pid: u32 = std::fs::read_to_string(&pidfile)
            .expect("pidfile")
            .lines()
            .next()
            .and_then(|line| line.trim().parse().ok())
            .expect("warm server pid");
        assert!(process_alive(warm_pid));

        // Another session holds the workspace mutation lock; this session's
        // edit queues behind it and captures the mode at dispatch entry.
        let _held = locks
            .acquire(SessionId::new(), workspace.path())
            .await
            .expect("blocker holds the lock");
        let pending = {
            let dispatcher = Arc::clone(&dispatcher);
            let invocation = invocation("fn main() { let late = 1; }\n");
            tokio::spawn(async move { dispatcher.dispatch(invocation).await })
        };
        tokio::time::sleep(Duration::from_millis(300)).await;
        // The session loses prompt-free shell while the edit waits.
        permissions.set(session, PermissionMode::AutoEdit);
        drop(_held);

        let output = pending
            .await
            .expect("task")
            .expect("edit still succeeds once the lock is free");
        assert!(
            !output.contains("[lsp]"),
            "revoked permission must not yield diagnostics: {output}"
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while process_alive(warm_pid) && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            !process_alive(warm_pid),
            "the warm server must be retired when authorization is denied"
        );
        manager.shutdown().await;
        let _ = std::fs::remove_file(&logfile);
    }

    #[cfg(unix)]
    const MOCK_LSP_STALL_SCRIPT: &str = r#"#!/bin/sh
# Responds to initialize, then never reads or writes again: client stdin
# writes only complete until the OS pipe buffer is full.
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
len=0
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') break ;;
    *) ;;
  esac
done
if [ "$len" -gt 0 ]; then
  dd bs=1 count="$len" 2>/dev/null > /dev/null
fi
send_frame '{"jsonrpc":"2.0","id":1,"result":{"capabilities":{"textDocumentSync":1}}}'
sleep 300
"#;

    #[cfg(unix)]
    #[tokio::test]
    async fn stalled_server_stdin_write_times_out() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = write_mock_script(dir.path(), "stall_lsp.sh", MOCK_LSP_STALL_SCRIPT);
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &[], dir.path()).await;
            return;
        }
        let file = dir.path().join("main.rs");
        // Larger than any default OS pipe buffer, so the didOpen write for it
        // can only finish once the (stalled) server drains stdin.
        let text = format!("fn main() {{ /* {} */ }}\n", "x".repeat(256 * 1024));
        std::fs::write(&file, &text).expect("write");

        let mut server = start_mock_server(&script, &[], dir.path().to_path_buf()).await;
        let started = std::time::Instant::now();
        let result = server.diagnostics(dir.path(), &file).await;
        let elapsed = started.elapsed();
        server.shutdown();

        assert!(result.is_err(), "stalled stdin must fail, got {result:?}");
        assert!(
            elapsed >= Duration::from_millis(1500),
            "write returned before the timeout could fire: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_secs(10),
            "stdin write timeout did not fire: {elapsed:?}"
        );
    }

    #[cfg(unix)]
    const MOCK_LSP_FLOOD_SCRIPT: &str = r#"#!/bin/sh
# Responds to initialize, then sends one server request with a huge id and
# stops reading stdin: writing the response can only block on the full pipe.
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
big_id=$(head -c 300000 /dev/zero | tr '\000' a)
len=0
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') break ;;
    *) ;;
  esac
done
if [ "$len" -gt 0 ]; then
  dd bs=1 count="$len" 2>/dev/null > /dev/null
fi
send_frame '{"jsonrpc":"2.0","id":1,"result":{"capabilities":{"textDocumentSync":1}}}'
send_frame "{\"jsonrpc\":\"2.0\",\"id\":\"$big_id\",\"method\":\"workspace/configuration\",\"params\":{\"items\":[]}}"
sleep 300
"#;

    #[cfg(unix)]
    const MOCK_LSP_EMPTY_SCRIPT: &str = r#"#!/bin/sh
# Replies to didOpen/didChange with an empty diagnostics list.
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
while IFS= read -r line || [ -n "$line" ]; do
  line=${line%"$cr"}
  case "$line" in
    [Cc]ontent-[Ll]ength:*)
      len=${line#*:}
      len=$(printf '%s' "$len" | tr -d ' \r')
      ;;
    '') continue ;;
    *) continue ;;
  esac
  IFS= read -r blank || exit 0
  blank=${blank%"$cr"}
  while [ -n "$blank" ]; do
    IFS= read -r blank || exit 0
    blank=${blank%"$cr"}
  done
  body=$(dd bs=1 count="$len" 2>/dev/null)
  case "$body" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}"
      ;;
    *'"method":"textDocument/didOpen"'*|*'"method":"textDocument/didChange"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      send_frame "{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"diagnostics\":[]}}"
      ;;
    *) ;;
  esac
done
"#;

    #[cfg(unix)]
    #[tokio::test]
    async fn top_level_server_request_cannot_extend_diagnostics_deadline() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = write_mock_script(dir.path(), "flood_lsp.sh", MOCK_LSP_FLOOD_SCRIPT);
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &[], dir.path()).await;
            return;
        }
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");

        let mut server = start_mock_server(&script, &[], dir.path().to_path_buf()).await;
        let wait_deadline = std::time::Instant::now() + Duration::from_secs(5);
        while server.rx.is_empty() && std::time::Instant::now() < wait_deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!server.rx.is_empty(), "flood request was not queued");
        server.diagnostics_timeout = Duration::from_millis(300);
        let started = std::time::Instant::now();
        let result = server.diagnostics(dir.path(), &file).await;
        let elapsed = started.elapsed();
        server.shutdown();

        assert!(
            result.is_err(),
            "overlong server request must fail: {result:?}"
        );
        assert!(
            elapsed < Duration::from_millis(1500),
            "server request handling outlived the diagnostics deadline: {elapsed:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropped_messages_never_report_empty_diagnostics() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = write_mock_script(dir.path(), "empty_lsp.sh", MOCK_LSP_EMPTY_SCRIPT);
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &[], dir.path()).await;
            return;
        }
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");

        let mut server = start_mock_server(&script, &[], dir.path().to_path_buf()).await;
        let clean = server.diagnostics(dir.path(), &file).await;
        assert!(
            matches!(clean, Ok(None)),
            "expected Ok(None), got {clean:?}"
        );
        server.dropped.store(true, Ordering::Release);
        let flagged = server.diagnostics(dir.path(), &file).await;
        server.shutdown();
        assert!(
            flagged.is_err(),
            "empty diagnostics after dropped data must not look clean: {flagged:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn timeout_marks_server_lost_and_dropped_messages_fail() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = write_mock_script(dir.path(), "stall_lsp.sh", MOCK_LSP_STALL_SCRIPT);
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &[], dir.path()).await;
            return;
        }
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");

        let mut server = start_mock_server(&script, &[], dir.path().to_path_buf()).await;
        // No dropped messages: a plain timeout retires the server because a
        // late unversioned publication could otherwise hit the next edit.
        let quiet = server.diagnostics(dir.path(), &file).await;
        assert_eq!(
            quiet,
            Err(DiagnosticsError::TimedOut),
            "timeout must mark the server lost"
        );

        // A dropped message may have been this document's diagnostics, so the
        // same timeout must fail instead of claiming a clean file.
        server.dropped.store(true, Ordering::Release);
        let flagged = server.diagnostics(dir.path(), &file).await;
        server.shutdown();
        assert_eq!(
            flagged,
            Err(DiagnosticsError::Failed),
            "dropped messages must not look clean"
        );
    }

    #[tokio::test]
    async fn read_message_parses_frame_and_caps_oversized_headers() {
        let body = "{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":null}";
        let stream = format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
        let mut reader = BufReader::new(std::io::Cursor::new(stream));
        let (bytes, value) = read_message(&mut reader)
            .await
            .expect("frame")
            .expect("message");
        assert_eq!(bytes, body.len());
        assert_eq!(value["id"], 7);

        // A header line with no newline must fail at the cap, not grow forever.
        let junk = vec![b'A'; MAX_LSP_HEADER_LINE_BYTES + 16];
        let mut reader = BufReader::new(std::io::Cursor::new(junk));
        let error = read_message(&mut reader)
            .await
            .expect_err("oversized header line must fail");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    #[tokio::test]
    async fn reader_task_bounds_queued_bytes_and_flags_drops() {
        let filler = "x".repeat(400 * 1024);
        let body =
            format!("{{\"method\":\"window/logMessage\",\"params\":{{\"message\":\"{filler}\"}}}}");
        let mut stream = Vec::new();
        for _ in 0..6 {
            stream.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
            stream.extend_from_slice(body.as_bytes());
        }
        let (tx, mut rx) = mpsc::channel(64);
        let queue_bytes = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        reader_task(
            BufReader::new(std::io::Cursor::new(stream)),
            tx,
            Arc::clone(&queue_bytes),
            Arc::clone(&dropped),
        )
        .await;

        let expected = MAX_LSP_QUEUED_BYTES / body.len();
        assert!(expected < 6, "six frames must exceed the queue budget");
        let mut queued = 0usize;
        let mut count = 0usize;
        while let Ok(message) = rx.try_recv() {
            queued += message.bytes;
            count += 1;
        }
        assert_eq!(count, expected);
        assert_eq!(queued, expected * body.len());
        assert!(queued <= MAX_LSP_QUEUED_BYTES);
        assert!(queue_bytes.load(Ordering::Acquire) <= MAX_LSP_QUEUED_BYTES);
        assert!(
            dropped.load(Ordering::Acquire),
            "over-budget message must be flagged"
        );
    }

    #[tokio::test]
    async fn reader_task_flags_malformed_input_as_dropped() {
        let stream = b"Content-Length: 3\r\n\r\nnot".to_vec();
        let (tx, mut rx) = mpsc::channel(4);
        let queue_bytes = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        reader_task(
            BufReader::new(std::io::Cursor::new(stream)),
            tx,
            Arc::clone(&queue_bytes),
            Arc::clone(&dropped),
        )
        .await;

        assert!(
            dropped.load(Ordering::Acquire),
            "malformed input must flag lost data"
        );
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn reader_task_flags_channel_full_drops() {
        let body = "{\"method\":\"window/logMessage\"}";
        let mut stream = Vec::new();
        for _ in 0..3 {
            stream.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
            stream.extend_from_slice(body.as_bytes());
        }
        let (tx, mut rx) = mpsc::channel(1);
        let queue_bytes = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        reader_task(
            BufReader::new(std::io::Cursor::new(stream)),
            tx,
            Arc::clone(&queue_bytes),
            Arc::clone(&dropped),
        )
        .await;

        assert!(dropped.load(Ordering::Acquire), "full channel must flag");
        let first = rx.try_recv().expect("one message queued");
        assert!(rx.try_recv().is_err(), "channel holds only one");
        assert_eq!(queue_bytes.load(Ordering::Acquire), first.bytes);
    }

    #[test]
    fn document_versions_bounds_open_documents_and_evicts_lru() {
        let mut docs = DocumentVersions::default();
        let mut last_version = 0;
        for index in 0..MAX_OPEN_DOCUMENTS {
            let (open, version, evicted) = docs.touch(&format!("file{index}"));
            assert!(!open);
            assert!(version > last_version, "versions must increase");
            last_version = version;
            assert!(evicted.is_none());
        }
        let (open, version, evicted) = docs.touch("file0");
        assert!(open);
        assert!(version > last_version);
        last_version = version;
        assert!(evicted.is_none());
        // file0 was just touched, so file1 is the least recently used.
        let (open, version, evicted) = docs.touch("extra");
        assert!(!open);
        assert!(version > last_version);
        last_version = version;
        assert_eq!(evicted.as_deref(), Some("file1"));
        // Reopening the evicted document must not restart the numbering: a
        // late publication for the earlier open still carries those versions.
        let (open, version, evicted) = docs.touch("file1");
        assert!(!open);
        assert!(
            version > last_version,
            "a reopened document must never reuse a version"
        );
        // The table is full, so the reopen evicts its own LRU (`file2`).
        assert_eq!(evicted.as_deref(), Some("file2"));
    }

    #[test]
    fn warm_servers_lru_bounds_entries() {
        let key = |name: &str| ServerKey {
            language: LspLanguage::Rust,
            root: PathBuf::from(name),
        };
        let mut map = WarmServers::<u32>::default();
        for index in 0..MAX_WARM_SERVERS {
            assert!(
                map.insert(key(&format!("w{index}")), index as u32)
                    .is_none()
            );
        }
        assert_eq!(map.entries.len(), MAX_WARM_SERVERS);
        // Touching w0 makes w1 the least recently used entry.
        assert_eq!(map.get(&key("w0")), Some(0));
        assert_eq!(map.insert(key("w4"), 4), Some(1));
        assert!(map.get(&key("w1")).is_none());
        assert_eq!(map.entries.len(), MAX_WARM_SERVERS);
        assert_eq!(map.remove(&key("w4")), Some(4));
        assert_eq!(map.remove(&key("w1")), None);
        assert_eq!(map.drain().len(), MAX_WARM_SERVERS - 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn document_lru_eviction_sends_didclose() {
        let root = tempfile::tempdir().expect("root");
        let script = write_mock_script(root.path(), "cargo", MOCK_LSP_SCRIPT);
        let pidfile = root.path().join("mock.pid");
        let logfile = root.path().join("mock.log");
        let manager = LspManager::new().with_command(
            LspLanguage::Rust,
            script.to_string_lossy().into_owned(),
            vec![
                pidfile.to_string_lossy().into_owned(),
                logfile.to_string_lossy().into_owned(),
            ],
        );
        for index in 0..=MAX_OPEN_DOCUMENTS {
            let file = root.path().join(format!("f{index}.rs"));
            std::fs::write(&file, "fn main() {}\n").expect("write");
            let summary = manager
                .diagnostics_after_edit(root.path(), &file, allow_all)
                .await;
            assert!(summary.is_some(), "edit {index} should get diagnostics");
        }
        let log = std::fs::read_to_string(&logfile).expect("log");
        assert!(log.lines().any(|line| line == "didClose"), "{log}");
        manager.shutdown().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn warm_server_lru_eviction_terminates_the_oldest_server() {
        let server_args = [
            "-c".to_string(),
            MOCK_LSP_SCRIPT.to_string(),
            "mock_lsp".to_string(),
            "mock.pid".to_string(),
            "mock.log".to_string(),
        ];
        if !sandbox_available() {
            let dir = tempfile::tempdir().expect("root");
            assert_no_server_without_sandbox(Path::new("/bin/sh"), &server_args, dir.path()).await;
            return;
        }
        let manager = LspManager::new().with_command(LspLanguage::Rust, "/bin/sh", server_args);
        let mut roots = Vec::new();
        for _ in 0..=MAX_WARM_SERVERS {
            let root = tempfile::tempdir().expect("root");
            let file = root.path().join("main.rs");
            std::fs::write(&file, "fn main() { let unused = 1; }\n").expect("write");
            let summary = manager
                .diagnostics_after_edit(root.path(), &file, allow_all)
                .await;
            assert!(
                summary.is_some(),
                "edit under {} must get diagnostics: a server that never \
                 started fails here, not at the log check",
                root.path().display()
            );
            roots.push(root);
        }

        let first_root = std::fs::canonicalize(roots[0].path()).expect("canonical root");
        let logfile = roots[0].path().join("mock.log");
        let log = std::fs::read_to_string(&logfile).expect("log");
        let first_pid = log
            .lines()
            .find_map(|line| {
                let rest = line.strip_prefix("start ")?;
                let (pid, cwd) = rest.split_once(' ')?;
                (Path::new(cwd) == first_root.as_path())
                    .then(|| pid.parse::<u32>().ok())
                    .flatten()
            })
            .expect("first warm server logged its pid");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while process_alive(first_pid) && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            !process_alive(first_pid),
            "evicted warm server {first_pid} still running"
        );
        assert_eq!(
            manager.servers.lock().expect("servers").entries.len(),
            MAX_WARM_SERVERS
        );
        manager.shutdown().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn evicted_server_failure_keeps_replacement_and_key() {
        let root = tempfile::tempdir().expect("root");
        let script = write_mock_script(root.path(), "empty_lsp.sh", MOCK_LSP_EMPTY_SCRIPT);
        if !sandbox_available() {
            assert_no_server_without_sandbox(&script, &[], root.path()).await;
            return;
        }

        let evicted = start_mock_server(&script, &[], root.path().to_path_buf()).await;
        let replacement = start_mock_server(&script, &[], root.path().to_path_buf()).await;
        let evicted_guard = evicted.guard.clone();
        let replacement_guard = replacement.guard.clone();
        let replacement_untrusted = Arc::clone(&replacement.untrusted);
        let evicted = Arc::new(AsyncMutex::new(evicted));
        let replacement = Arc::new(AsyncMutex::new(replacement));

        let manager = LspManager::new();
        let key = ServerKey {
            language: LspLanguage::Rust,
            root: root.path().to_path_buf(),
        };
        // Model the race: the LRU evicted `evicted` while a request was still
        // in flight on it, and a newer request installed `replacement` under
        // the very same key.
        manager.servers.lock().expect("servers").insert(
            key.clone(),
            ServerEntry {
                server: Arc::clone(&replacement),
                guard: replacement_guard,
                untrusted: replacement_untrusted,
                command: ServerCommand {
                    program: script.to_string_lossy().into_owned(),
                    args: Vec::new(),
                },
            },
        );

        // The in-flight request on the evicted server now fails.
        manager.forget_failed_server(&key, &evicted);
        {
            let servers = manager.servers.lock().expect("servers");
            let stored = servers.entries.get(&key).expect("replacement stays warm");
            assert!(
                Arc::ptr_eq(&stored.server, &replacement),
                "the failed evicted server must not evict its replacement"
            );
        }
        assert!(
            !manager.failed.lock().expect("failed").contains(&key),
            "an evicted server's failure must not poison the replacement's key"
        );

        // Bookkeeping for the server actually stored under the key still
        // removes it and records the failure.
        manager.forget_failed_server(&key, &replacement);
        assert!(manager.servers.lock().expect("servers").entries.is_empty());
        assert!(manager.failed.lock().expect("failed").contains(&key));

        drop(evicted_guard);
        drop(evicted);
        manager.shutdown().await;
        drop(replacement);
    }

    #[cfg(unix)]
    #[test]
    fn sanitize_path_for_child_keeps_only_trusted_directories() {
        let workspace = tempfile::tempdir().expect("workspace");
        let outside = tempfile::tempdir().expect("outside");
        let inside_dir = workspace.path().join("tools");
        std::fs::create_dir_all(&inside_dir).expect("mkdir");

        let joined = std::env::join_paths([
            Path::new("relative"),
            Path::new(""),
            inside_dir.as_path(),
            outside.path(),
        ])
        .expect("join path");
        let sanitized =
            sanitize_path_for_child(Some(&joined), workspace.path()).expect("trusted entries");
        assert_eq!(
            std::env::split_paths(&sanitized).collect::<Vec<_>>(),
            vec![outside.path().to_path_buf()],
            "relative, empty and workspace PATH entries must not reach the child"
        );

        // When nothing is trusted the child gets no PATH at all, and a
        // wrapper-based server then fails to start instead of resolving a
        // repository-supplied interpreter.
        let untrusted = std::env::join_paths([Path::new(""), Path::new(".")]).expect("join path");
        assert!(sanitize_path_for_child(Some(&untrusted), workspace.path()).is_none());
        assert!(sanitize_path_for_child(None, workspace.path()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_program_rejects_relative_empty_and_workspace_entries() {
        use std::os::unix::fs::PermissionsExt;

        let make_executable = |dir: &Path, name: &str| {
            std::fs::create_dir_all(dir).expect("mkdir");
            let file = dir.join(name);
            std::fs::write(&file, "#!/bin/sh\nexit 0\n").expect("write");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        };
        let workspace = tempfile::tempdir().expect("workspace");
        let outside = tempfile::tempdir().expect("outside");
        let name = "fcode-lsp-probe-binary";
        let inside_dir = workspace.path().join("tools");
        make_executable(&inside_dir, name);
        make_executable(outside.path(), name);

        // An absolute PATH directory inside the workspace is rejected: the
        // child must never execute a program shipped by the repository.
        let inside = std::env::join_paths([&inside_dir]).expect("join inside");
        assert!(resolve_program_in(name, workspace.path(), Some(&inside)).is_none());

        // Empty and relative PATH entries are skipped outright: they would
        // resolve against the child's directory (the workspace).
        let relative =
            std::env::join_paths([Path::new("tools"), Path::new("")]).expect("join relative");
        assert!(resolve_program_in(name, workspace.path(), Some(&relative)).is_none());
        assert!(resolve_program_in(name, workspace.path(), Some(OsStr::new(""))).is_none());

        // An absolute directory outside the workspace is accepted.
        let outside_path = std::env::join_paths([outside.path()]).expect("join outside");
        assert_eq!(
            resolve_program_in(name, workspace.path(), Some(&outside_path)).as_deref(),
            Some(outside.path().join(name).as_path())
        );

        // A relative program path with separators is rejected even though the
        // file exists inside the workspace (spawn cwd would find it).
        assert!(
            resolve_program_in("tools/fcode-lsp-probe-binary", workspace.path(), None).is_none()
        );
    }
}
