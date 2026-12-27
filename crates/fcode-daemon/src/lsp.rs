// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Optional, fail-safe post-edit LSP diagnostics.
//!
//! The manager is deliberately best-effort: missing binaries, disabled mode,
//! startup failures, protocol errors, and timeouts all degrade to `None` so
//! file edits never fail because of a language server. Each warm server runs
//! in its own process group on Unix and inside a kill-on-close Windows Job
//! Object so dropping or shutting down the manager terminates the full tree.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use tokio::task::JoinHandle;
use tokio::time::Instant;

const INIT_TIMEOUT: Duration = Duration::from_secs(2);
const DIAGNOSTICS_TIMEOUT: Duration = Duration::from_millis(1200);
const MAX_DIAGNOSTICS: usize = 12;
const MAX_DIAGNOSTIC_MESSAGE_CHARS: usize = 240;
const MAX_LSP_OUTPUT_BYTES: usize = 4096;
const MAX_LSP_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_LSP_HEADER_LINES: usize = 64;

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

struct ProcessGuard {
    pid: u32,
    killed: AtomicBool,
    #[cfg(windows)]
    job: StdMutex<Option<fcode_winjob::JobObject>>,
}

impl ProcessGuard {
    fn new(pid: u32) -> Self {
        Self {
            pid,
            killed: AtomicBool::new(false),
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
        kill_process_group(self.pid);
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

#[cfg(unix)]
fn kill_process_group(pid: u32) {
    if pid <= 1 {
        return;
    }
    let _ = std::process::Command::new("kill")
        .arg("-KILL")
        .arg(format!("-{pid}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

struct LspServer {
    language: LspLanguage,
    guard: Arc<ProcessGuard>,
    stdin: ChildStdin,
    rx: mpsc::Receiver<Value>,
    reader_task: Option<JoinHandle<()>>,
    next_id: i64,
    documents: HashMap<String, i64>,
    diagnostics_timeout: Duration,
}

impl LspServer {
    async fn start(command: ServerCommand, root: PathBuf, language: LspLanguage) -> Option<Self> {
        let root_uri = url::Url::from_directory_path(&root).ok()?.to_string();
        let root_name = root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("workspace")
            .to_string();

        let mut child_command = tokio::process::Command::new(&command.program);
        child_command
            .args(&command.args)
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .env_clear();
        for key in [
            "PATH",
            "HOME",
            "USERPROFILE",
            "SYSTEMROOT",
            "PATHEXT",
            "APPDATA",
            "LOCALAPPDATA",
            "TMP",
            "TEMP",
            "TMPDIR",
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
        #[cfg(unix)]
        child_command.process_group(0);
        let mut child = child_command.spawn().ok()?;
        let pid = child.id()?;
        let guard = Arc::new(ProcessGuard::new(pid));
        #[cfg(windows)]
        {
            let handle = match child.raw_handle() {
                Some(handle) => handle,
                None => {
                    let _ = child.start_kill();
                    guard.kill();
                    return None;
                }
            };
            let job = match fcode_winjob::JobObject::create() {
                Ok(job) => job,
                Err(_) => {
                    let _ = child.start_kill();
                    guard.kill();
                    return None;
                }
            };
            if job.assign(handle).is_err() {
                let _ = child.start_kill();
                guard.kill();
                return None;
            }
            guard.attach_job(job);
        }
        let stdin = match child.stdin.take() {
            Some(stdin) => stdin,
            None => {
                guard.kill();
                return None;
            }
        };
        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                guard.kill();
                return None;
            }
        };
        tokio::spawn(async move {
            let _ = child.wait().await;
        });
        let (tx, rx) = mpsc::channel(256);
        let reader_task = tokio::spawn(reader_task(stdout, tx));
        let mut server = Self {
            language,
            guard,
            stdin,
            rx,
            reader_task: Some(reader_task),
            next_id: 1,
            documents: HashMap::new(),
            diagnostics_timeout: DIAGNOSTICS_TIMEOUT,
        };

        let initialize = json!({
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
        self.stdin
            .write_all(header.as_bytes())
            .await
            .map_err(|_| ())?;
        self.stdin.write_all(&body).await.map_err(|_| ())?;
        self.stdin.flush().await.map_err(|_| ())?;
        Ok(())
    }

    async fn next_until(&mut self, deadline: Instant) -> Option<Value> {
        match tokio::time::timeout_at(deadline, self.rx.recv()).await {
            Ok(Some(value)) => Some(value),
            _ => None,
        }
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
            let incoming = self.next_until(deadline).await.ok_or(())?;
            if incoming.get("method").is_none()
                && incoming.get("id").and_then(Value::as_i64) == Some(id)
            {
                if incoming.get("error").is_some() {
                    return Err(());
                }
                return Ok(incoming.get("result").cloned().unwrap_or(Value::Null));
            }
            self.handle_incoming(&incoming).await;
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

    async fn handle_incoming(&mut self, message: &Value) {
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return;
        };
        let Some(id) = message.get("id").cloned() else {
            return;
        };
        let result = if method == "workspace/configuration" {
            let count = message
                .pointer("/params/items")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            json!(vec![Value::Null; count])
        } else {
            Value::Null
        };
        let response = json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        });
        let _ = self.write_message(&response).await;
    }

    async fn diagnostics(
        &mut self,
        workspace_root: &Path,
        path: &Path,
    ) -> Result<Option<String>, ()> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(_) => return Ok(None),
        };
        let uri = match url::Url::from_file_path(path) {
            Ok(uri) => uri.to_string(),
            Err(_) => return Ok(None),
        };
        let version = if let Some(current) = self.documents.get_mut(&uri) {
            *current += 1;
            let version = *current;
            let params = json!({
                "textDocument": {"uri": uri, "version": version},
                "contentChanges": [{"text": text}]
            });
            self.notify("textDocument/didChange", params).await?;
            version
        } else {
            let version = 1;
            self.documents.insert(uri.clone(), version);
            let language_id = self.language.language_id(path);
            let params = json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": version,
                    "text": text
                }
            });
            self.notify("textDocument/didOpen", params).await?;
            version
        };

        let deadline = Instant::now() + self.diagnostics_timeout;
        loop {
            let Some(message) = self.next_until(deadline).await else {
                if self.rx.is_closed() {
                    return Err(());
                }
                return Ok(None);
            };
            let Some(method) = message.get("method").and_then(Value::as_str) else {
                continue;
            };
            if message.get("id").is_some() {
                self.handle_incoming(&message).await;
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
            let diagnostics = params
                .and_then(|params| params.get("diagnostics"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            return Ok(format_diagnostics(workspace_root, path, &diagnostics));
        }
    }
}

impl Drop for LspServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn reader_task(stdout: ChildStdout, tx: mpsc::Sender<Value>) {
    let mut reader = BufReader::new(stdout);
    while let Ok(Some(value)) = read_message(&mut reader).await {
        match tx.try_send(value) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {}
            Err(mpsc::error::TrySendError::Closed(_)) => break,
        }
    }
}

async fn read_message<R: AsyncBufRead + Unpin>(reader: &mut R) -> std::io::Result<Option<Value>> {
    let mut content_length: Option<usize> = None;
    let mut header_lines = 0usize;
    loop {
        let mut line = Vec::new();
        let read = reader.read_until(b'\n', &mut line).await?;
        if read == 0 {
            if header_lines == 0 {
                return Ok(None);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "truncated LSP header",
            ));
        }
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
    Ok(Some(value))
}

fn format_diagnostics(workspace_root: &Path, path: &Path, diagnostics: &[Value]) -> Option<String> {
    if diagnostics.is_empty() {
        return None;
    }
    let total = diagnostics.len();
    let display = path
        .strip_prefix(workspace_root)
        .unwrap_or(path)
        .display()
        .to_string();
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
        let message = truncate_chars(&collapsed, MAX_DIAGNOSTIC_MESSAGE_CHARS);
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

struct ServerEntry {
    server: Arc<AsyncMutex<LspServer>>,
    guard: Arc<ProcessGuard>,
}

/// Optional manager for warm, workspace-scoped LSP server processes.
pub struct LspManager {
    enabled: bool,
    shutdown: AtomicBool,
    overrides: HashMap<LspLanguage, ServerCommand>,
    servers: StdMutex<HashMap<ServerKey, ServerEntry>>,
    failed: StdMutex<HashSet<ServerKey>>,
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
            .map(|servers| servers.len())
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
            servers: StdMutex::new(HashMap::new()),
            failed: StdMutex::new(HashSet::new()),
        }
    }

    /// Create a manager that always returns no diagnostics.
    #[must_use]
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            shutdown: AtomicBool::new(false),
            overrides: HashMap::new(),
            servers: StdMutex::new(HashMap::new()),
            failed: StdMutex::new(HashSet::new()),
        }
    }

    /// Build an enabled manager when `FCODE_LSP` is explicitly set to a truthy
    /// value. Unset or falsy values keep diagnostics disabled.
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

    fn resolve_command(&self, language: LspLanguage) -> Option<ServerCommand> {
        if let Some(command) = self.overrides.get(&language) {
            let program = resolve_program(&command.program)
                .unwrap_or_else(|| PathBuf::from(&command.program));
            return Some(ServerCommand {
                program: program.to_string_lossy().into_owned(),
                args: command.args.clone(),
            });
        }
        for (program, args) in language.default_candidates() {
            if let Some(path) = resolve_program(program) {
                return Some(ServerCommand {
                    program: path.to_string_lossy().into_owned(),
                    args: args.iter().map(|arg| (*arg).to_string()).collect(),
                });
            }
        }
        None
    }

    async fn get_or_start(
        &self,
        language: LspLanguage,
        root: PathBuf,
    ) -> Option<Arc<AsyncMutex<LspServer>>> {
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
        {
            let servers = self
                .servers
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(entry) = servers.get(&key) {
                return Some(entry.server.clone());
            }
        }
        let command = self.resolve_command(language)?;
        let Some(server) = LspServer::start(command, root, language).await else {
            self.failed
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(key);
            return None;
        };
        let guard = server.guard.clone();
        let server = Arc::new(AsyncMutex::new(server));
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
            let server = existing.server.clone();
            drop(servers);
            guard.kill();
            return Some(server);
        }
        servers.insert(
            key,
            ServerEntry {
                server: server.clone(),
                guard,
            },
        );
        drop(servers);
        Some(server)
    }

    /// Notify the warm server for `path` and return a bounded, concise
    /// diagnostic summary. Always returns `None` on unsupported files,
    /// disabled managers, binary absence, protocol failures, or timeouts.
    pub async fn diagnostics_after_edit(
        &self,
        workspace_root: &Path,
        path: &Path,
    ) -> Option<String> {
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
        let server = self.get_or_start(language, root.clone()).await?;
        let mut guard = server.lock().await;
        match guard.diagnostics(&root, &path).await {
            Ok(result) => result,
            Err(()) => {
                guard.shutdown();
                drop(guard);
                let key = ServerKey { language, root };
                self.servers
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .remove(&key);
                self.failed
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(key);
                drop(server);
                None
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
            servers.drain().map(|(_, entry)| entry).collect()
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
        for (_, entry) in servers.drain() {
            entry.guard.kill();
        }
    }
}

fn resolve_program(program: &str) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.is_absolute() || program.contains('/') || program.contains('\\') {
        return is_executable_file(path).then(|| path.to_path_buf());
    }
    let paths = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&paths) {
        let candidate = directory.join(program);
        if is_executable_file(&candidate) {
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
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        return true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disabled_and_missing_binary_managers_are_noops() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");

        let disabled = LspManager::disabled();
        assert!(
            disabled
                .diagnostics_after_edit(dir.path(), &file)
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
                .diagnostics_after_edit(dir.path(), &file)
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
trap 'kill "$grandchild" 2>/dev/null' 0
cr=$(printf '\r')
send_frame() {
  body="$1"
  len=$(printf '%s' "$body" | wc -c | tr -d ' ')
  printf 'Content-Length: %s\r\n\r\n%s' "$len" "$body"
}
send_diag() {
  uri="$1"
  body="{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"diagnostics\":[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":1}},\"severity\":1,\"source\":\"mock-lsp\",\"message\":\"mock diagnostic: unused value\"}]}}"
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
      send_diag "$uri"
      ;;
    *'"method":"textDocument/didChange"'*)
      printf 'didChange\n' >> "$logfile"
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      send_diag "$uri"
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
    #[tokio::test]
    async fn mock_lsp_injects_diagnostics_and_reaps_process_group() {
        use std::os::unix::fs::PermissionsExt;

        use fcode_core::{ToolDispatcher, ToolInvocation};
        use fcode_protocol::{SessionId, ToolCallId, TurnId};

        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("mock_lsp.sh");
        let pidfile = dir.path().join("mock.pid");
        let logfile = dir.path().join("mock.log");
        std::fs::write(&script, MOCK_LSP_SCRIPT).expect("write mock script");
        let mut permissions = std::fs::metadata(&script)
            .expect("script metadata")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&script, permissions).expect("chmod script");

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
}
