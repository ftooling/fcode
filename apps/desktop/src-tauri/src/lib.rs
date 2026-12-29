// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Tauri v2 desktop bridge for fcode.
//!
//! The webview never leaves loopback: every request targets the fixed daemon
//! URL through an allowlisted `/api/v1` path. The terminal is a real
//! `portable-pty` child, and custom provider config is validated before it is
//! written to `providers.toml`.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::ToSocketAddrs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Mutex;

use ignore::WalkBuilder;
use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};
use reqwest::redirect::Policy;
use serde::Deserialize;
use serde_json::{json, Value};
use specta::Type;
use tauri::ipc::Channel;
use tauri::{
    AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, Window, WindowEvent,
};
use tauri_specta::{collect_commands, collect_events, Builder};

mod tray;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The daemon must own a hidden console that its `git`, `wsl.exe` and `ssh`
/// children inherit. Never add `DETACHED_PROCESS`: Windows then ignores
/// `CREATE_NO_WINDOW`, and every console child opens a visible window.
#[cfg(windows)]
const DAEMON_CREATION_FLAGS: u32 = {
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
};

#[cfg(windows)]
fn windows_powershell_exe() -> PathBuf {
    let sysroot = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    sysroot
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

/// Only the loopback daemon is ever contacted; the URL follows the active
/// profile, and `FCODE_DAEMON_URL` is accepted only when it targets loopback.
pub(crate) fn daemon_url() -> String {
    let fallback = format!("http://127.0.0.1:{}", fcode_protocol::profile::http_port());
    let Ok(raw) = std::env::var("FCODE_DAEMON_URL") else {
        return fallback;
    };
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return fallback;
    }
    let Ok(url) = reqwest::Url::parse(trimmed) else {
        return fallback;
    };
    if url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return fallback;
    }
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    if matches!(host, "127.0.0.1" | "localhost" | "::1") {
        trimmed.to_string()
    } else {
        fallback
    }
}

#[derive(Debug, Clone, serde::Serialize, Deserialize, Type, tauri_specta::Event)]
struct PtyOutput(String);

/// Registration state for daemon SSE bridge streams.
///
/// A single lock covers both the pending-stop set and the live registrations, so
/// a stop can never slip between "was this already stopped?" and "register the
/// new stream" and leave a stream running after its client was disposed.
#[derive(Default)]
struct StreamRegistry {
    active: HashMap<String, Arc<AtomicBool>>,
    stopped: HashSet<String>,
}

/// Stop requests remembered for streams that have not registered yet.
const PENDING_STOP_LIMIT: usize = 64;

impl StreamRegistry {
    /// Registers `stream_id` and returns its cancellation flag. `None` means a
    /// stop already arrived, so the stream must not start at all.
    fn register(&mut self, stream_id: &str) -> Option<Arc<AtomicBool>> {
        if self.stopped.remove(stream_id) {
            return None;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.active
            .insert(stream_id.to_string(), Arc::clone(&cancelled));
        Some(cancelled)
    }

    /// Signals a live stream, or remembers the stop until it registers.
    fn stop(&mut self, stream_id: &str) {
        match self.active.remove(stream_id) {
            Some(cancelled) => cancelled.store(true, Ordering::Relaxed),
            None => {
                if self.stopped.len() < PENDING_STOP_LIMIT {
                    self.stopped.insert(stream_id.to_string());
                }
            }
        }
    }

    /// Drops the registration of a stream that ended on its own.
    fn finish(&mut self, stream_id: &str) {
        self.active.remove(stream_id);
    }
}

/// One named SSE frame forwarded from the daemon session stream.
#[derive(Debug, Clone, serde::Serialize, Type)]
struct DaemonStreamEvent {
    event: String,
    data: String,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize, Type)]
struct ClipboardImage {
    name: String,
    mime_type: String,
    data_base64: String,
    width: u32,
    height: u32,
    size_bytes: u32,
}

/// Encode bytes as standard base64 without pulling an extra runtime crate.
fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let first = chunk[0];
        let second = *chunk.get(1).unwrap_or(&0);
        let third = *chunk.get(2).unwrap_or(&0);
        output.push(TABLE[(first >> 2) as usize] as char);
        output.push(TABLE[(((first & 0b11) << 4) | (second >> 4)) as usize] as char);
        if chunk.len() > 1 {
            output.push(TABLE[(((second & 0b1111) << 2) | (third >> 6)) as usize] as char);
        } else {
            output.push('=');
        }
        if chunk.len() > 2 {
            output.push(TABLE[(third & 0b11_1111) as usize] as char);
        } else {
            output.push('=');
        }
    }
    output
}

struct PtyState {
    _master: Box<dyn portable_pty::MasterPty + Send>,
    child: Box<dyn Child + Send>,
    writer: SyncSender<Vec<u8>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Drop for PtyState {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

struct DesktopState {
    /// Per-window PTY sessions keyed by webview window label so multiple
    /// windows never share terminal state or cross-talk on PTY output events.
    pty: Mutex<HashMap<String, PtyState>>,
    workspace: Mutex<PathBuf>,
    /// Per-window launch route (`cwd` / `session`) consumed by a new window.
    window_routes: Mutex<HashMap<String, String>>,
    /// Daemon SSE bridge streams plus stops that outran their registration.
    streams: Mutex<StreamRegistry>,
    next_window_id: AtomicU64,
}

impl Default for DesktopState {
    fn default() -> Self {
        Self {
            pty: Mutex::new(HashMap::new()),
            workspace: Mutex::new(resolve_initial_workspace()),
            window_routes: Mutex::new(HashMap::new()),
            streams: Mutex::new(StreamRegistry::default()),
            next_window_id: AtomicU64::new(1),
        }
    }
}

fn is_unsafe_startup_dir(path: &Path) -> bool {
    let text = path.to_string_lossy().to_ascii_lowercase();
    text == "/"
        || text == "\\"
        || text.ends_with("\\system32")
        || text.ends_with("/system32")
        || text.ends_with("\\syswow64")
}

fn resolve_initial_workspace() -> PathBuf {
    if let Ok(env_ws) = std::env::var("FCODE_WORKSPACE") {
        let p = PathBuf::from(env_ws);
        if p.is_dir() {
            return dunce::canonicalize(&p).unwrap_or(p);
        }
    }
    let last_file = data_dir().join("last_workspace");
    if let Ok(saved) = std::fs::read_to_string(&last_file) {
        let p = PathBuf::from(saved.trim());
        if p.is_dir() {
            return dunce::canonicalize(&p).unwrap_or(p);
        }
    }
    if let Ok(cur) = std::env::current_dir() {
        if cur.is_dir() && !is_unsafe_startup_dir(&cur) {
            return dunce::canonicalize(&cur).unwrap_or(cur);
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(h) = home {
        for sub in ["work", "projects", "Documents"] {
            let candidate = h.join(sub);
            if candidate.is_dir() {
                return dunce::canonicalize(&candidate).unwrap_or(candidate);
            }
        }
        if h.is_dir() {
            return h;
        }
    }
    PathBuf::from(".")
}

fn remember_workspace(path: &Path) {
    let dir = data_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join("last_workspace"), path.display().to_string());
    }
}

fn daemon_binary_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let names: &[&str] = if cfg!(windows) {
        &[
            "fcode-daemon-x86_64-pc-windows-msvc.exe",
            "fcode-daemon.exe",
        ]
    } else {
        &["fcode-daemon", "fcode-daemon-x86_64-unknown-linux-gnu"]
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in names {
                out.push(dir.join(name));
            }
        }
    }
    #[cfg(windows)]
    {
        if let Some(local_appdata) = std::env::var_os("LOCALAPPDATA") {
            if !local_appdata.is_empty() {
                let app_dir = fcode_protocol::profile::profile_dir_name(
                    "fcode",
                    fcode_protocol::profile::active_profile(),
                );
                out.push(
                    PathBuf::from(local_appdata)
                        .join(app_dir)
                        .join("bin")
                        .join("fcode-daemon.exe"),
                );
            }
        }
    }
    #[cfg(not(windows))]
    {
        for prefix in ["/usr/local/bin", "/usr/bin"] {
            out.push(PathBuf::from(prefix).join("fcode-daemon"));
        }
    }
    out
}

async fn ensure_daemon_running() {
    let daemon = daemon_url();
    let Ok(probe) = reqwest::Client::builder()
        .redirect(Policy::none())
        .timeout(std::time::Duration::from_millis(500))
        .build()
    else {
        return;
    };
    if let Ok(resp) = probe.get(format!("{daemon}/healthz")).send().await {
        if resp.status().is_success() {
            if let Ok(text) = resp.text().await {
                if text.contains("\"ok\"") || text.contains("fcode") {
                    return;
                }
            }
        }
    }

    let data = data_dir();
    let _ = std::fs::create_dir_all(&data);
    #[cfg(unix)]
    let _ = std::fs::create_dir_all(data.join("ipc"));
    let log = std::fs::File::create(data.join("daemon.log")).ok();

    for bin in daemon_binary_candidates() {
        let mut cmd = std::process::Command::new(&bin);
        cmd.arg("--db")
            .arg(data.join("fcode.sqlite3"))
            .arg("--http")
            .arg(format!("127.0.0.1:{}", fcode_protocol::profile::http_port()))
            .env(
                "FCODE_PROFILE",
                fcode_protocol::profile::active_profile().as_str(),
            )
            .env("FCODE_DATA_DIR", &data)
            .stdin(std::process::Stdio::null());
        #[cfg(unix)]
        cmd.arg("--socket").arg(data.join("ipc").join("fcode.sock"));
        if let Some(ref f) = log {
            if let (Ok(out), Ok(err)) = (f.try_clone(), f.try_clone()) {
                cmd.stdout(out).stderr(err);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Own process group so closing the desktop window or terminal
            // signal does not tear down a shared daemon running active turns.
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(DAEMON_CREATION_FLAGS);
        }
        if let Ok(child) = cmd.spawn() {
            // Deliberately hand the child to the OS: dropping the handle never
            // kills the daemon. Reopen attaches to the healthy daemon via the
            // health probe above and replays journal events. The daemon writes
            // its own pid once it holds the port and IPC listener.
            drop(child);
            for _ in 0..40 {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                if probe
                    .get(format!("{daemon}/healthz"))
                    .send()
                    .await
                    .is_ok_and(|r| r.status().is_success())
                {
                    return;
                }
            }
            return;
        }
    }
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(Policy::none())
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(620))
        .build()
        .map_err(|error| error.to_string())
}

fn blocked_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => {
            let octets = ip.octets();
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_documentation()
                || octets[0] == 0
                || octets[0] >= 240
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
                || (octets[0] == 198 && matches!(octets[1], 18 | 19))
                || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
        }
        std::net::IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped().or_else(|| ip.to_ipv4()) {
                return blocked_ip(std::net::IpAddr::V4(v4));
            }
            let segments = ip.segments();
            if segments[0] == 0x0064 && segments[1] == 0xff9b {
                return true;
            }
            if segments[0] == 0x2001 && segments[1] == 0 {
                let encoded = u32::from_be_bytes([
                    (segments[6] >> 8) as u8,
                    segments[6] as u8,
                    (segments[7] >> 8) as u8,
                    segments[7] as u8,
                ]);
                let embedded = std::net::Ipv4Addr::from(!encoded);
                if blocked_ip(std::net::IpAddr::V4(embedded)) {
                    return true;
                }
            }
            if segments[0] == 0x2002 {
                let embedded = std::net::Ipv4Addr::new(
                    (segments[1] >> 8) as u8,
                    segments[1] as u8,
                    (segments[2] >> 8) as u8,
                    segments[2] as u8,
                );
                if blocked_ip(std::net::IpAddr::V4(embedded)) {
                    return true;
                }
            }
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || (segments[0] & 0xffc0) == 0xfec0
        }
    }
}

fn validate_network_host(url: &reqwest::Url, allow_loopback: bool) -> Result<(), String> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URL must not contain credentials".to_string());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "URL has no host".to_string())?
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    if matches!(
        host.as_str(),
        "localhost"
            | "metadata"
            | "metadata.google.internal"
            | "metadata.azure.internal"
            | "instance-data"
            | "instance-data.ec2.internal"
    ) || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(format!("host `{host}` is not publicly routable"));
    }
    if allow_loopback && matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        return Ok(());
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if blocked_ip(ip) {
            return Err(format!("address `{ip}` is not publicly routable"));
        }
    }
    let port = url.port_or_known_default().unwrap_or(443);
    let addresses = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|error| format!("DNS resolution failed: {error}"))?
        .collect::<Vec<_>>();
    if addresses.is_empty() {
        return Err("DNS returned no addresses".to_string());
    }
    for address in &addresses {
        if blocked_ip(address.ip()) {
            return Err(format!(
                "address `{}` is not publicly routable",
                address.ip()
            ));
        }
    }
    Ok(())
}

fn validate_path(path: &str) -> Result<(), String> {
    if !(path == "/healthz" || path.starts_with("/api/v1/")) {
        return Err("path is outside the fcode daemon API".to_string());
    }
    if path.contains("..") || path.contains("://") || path.contains(char::is_whitespace) {
        return Err("path contains forbidden characters".to_string());
    }
    Ok(())
}

async fn response_text(response: reqwest::Response) -> Result<String, String> {
    let status = response.status();
    let text = response.text().await.map_err(|error| error.to_string())?;
    if !status.is_success() {
        return Err(format!(
            "daemon HTTP {}: {}",
            status.as_u16(),
            text.chars().take(600).collect::<String>()
        ));
    }
    Ok(text)
}

#[tauri::command]
#[specta::specta]
async fn daemon_health() -> Result<String, String> {
    let response = client()?
        .get(format!("{}/healthz", daemon_url()))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    response_text(response).await
}

#[tauri::command]
#[specta::specta]
async fn daemon_get(path: String) -> Result<String, String> {
    validate_path(&path)?;
    let response = client()?
        .get(format!("{}{path}", daemon_url()))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    response_text(response).await
}

#[tauri::command]
#[specta::specta]
async fn daemon_post(path: String, body: String) -> Result<String, String> {
    validate_path(&path)?;
    let body: Value = serde_json::from_str(&body).map_err(|error| error.to_string())?;
    let response = client()?
        .post(format!("{}{path}", daemon_url()))
        .json(&body)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    response_text(response).await
}

#[tauri::command]
#[specta::specta]
async fn daemon_patch(path: String, body: String) -> Result<String, String> {
    validate_path(&path)?;
    let body: Value = serde_json::from_str(&body).map_err(|error| error.to_string())?;
    let response = client()?
        .patch(format!("{}{path}", daemon_url()))
        .json(&body)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    response_text(response).await
}

#[tauri::command]
#[specta::specta]
async fn daemon_delete(path: String) -> Result<String, String> {
    validate_path(&path)?;
    let response = client()?
        .delete(format!("{}{path}", daemon_url()))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    response_text(response).await
}

#[tauri::command]
#[specta::specta]
async fn daemon_stream(
    state: State<'_, DesktopState>,
    path: String,
    stream_id: String,
    on_event: Channel<DaemonStreamEvent>,
) -> Result<(), String> {
    validate_path(&path)?;
    let trimmed = stream_id.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed != stream_id {
        return Err("stream_id must be 1..=128 non-padded characters".to_string());
    }
    // Registration and pending-stop consumption happen under one lock, so a
    // stop can never slip between the two and leave this stream running.
    let cancelled = {
        let mut registry = state
            .streams
            .lock()
            .map_err(|error| error.to_string())?;
        match registry.register(&stream_id) {
            Some(cancelled) => cancelled,
            None => return Ok(()),
        }
    };
    let result = forward_daemon_stream(&path, &cancelled, &on_event).await;
    if let Ok(mut registry) = state.streams.lock() {
        registry.finish(&stream_id);
    }
    result
}

#[tauri::command]
#[specta::specta]
fn daemon_stream_stop(
    state: State<'_, DesktopState>,
    stream_id: String,
) -> Result<(), String> {
    state
        .streams
        .lock()
        .map_err(|error| error.to_string())?
        .stop(&stream_id);
    Ok(())
}

/// Completes once the stream's stop flag is raised. Polls while an await that
/// the daemon controls (response headers, error body) is pending, so closing
/// the client interrupts those waits too instead of holding the request open
/// until headers arrive or the client timeout expires.
async fn await_cancellation(cancelled: &AtomicBool) {
    while !cancelled.load(Ordering::Relaxed) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

async fn forward_daemon_stream(
    path: &str,
    cancelled: &AtomicBool,
    on_event: &Channel<DaemonStreamEvent>,
) -> Result<(), String> {
    let request = client()?
        .get(format!("{}{path}", daemon_url()))
        .header("accept", "text/event-stream");
    let mut response = tokio::select! {
        result = request.send() => result.map_err(|error| error.to_string())?,
        () = await_cancellation(cancelled) => return Ok(()),
    };
    let status = response.status();
    if !status.is_success() {
        let text = tokio::select! {
            body = response.text() => body.unwrap_or_default(),
            () = await_cancellation(cancelled) => return Ok(()),
        };
        return Err(format!(
            "daemon HTTP {}: {}",
            status.as_u16(),
            text.chars().take(600).collect::<String>()
        ));
    }
    let mut decoder = fcode_provider::SseStreamDecoder::new();
    while !cancelled.load(Ordering::Relaxed) {
        match tokio::time::timeout(
            std::time::Duration::from_millis(200),
            response.chunk(),
        )
        .await
        {
            Ok(Ok(Some(chunk))) => {
                let events = decoder.feed(&chunk).map_err(|error| error.to_string())?;
                if !forward_stream_events(events, on_event) {
                    break;
                }
            }
            Ok(Ok(None)) => {
                let events = decoder.finish().map_err(|error| error.to_string())?;
                let _ = forward_stream_events(events, on_event);
                break;
            }
            Ok(Err(error)) => return Err(error.to_string()),
            Err(_) => {}
        }
    }
    Ok(())
}

fn forward_stream_events(
    events: Vec<fcode_provider::SseEvent>,
    on_event: &Channel<DaemonStreamEvent>,
) -> bool {
    for event in events {
        let Some(name) = event.event else {
            continue;
        };
        if !matches!(name.as_str(), "delta" | "session" | "lag" | "error") {
            continue;
        }
        if on_event
            .send(DaemonStreamEvent {
                event: name,
                data: event.data,
            })
            .is_err()
        {
            return false;
        }
    }
    true
}

#[tauri::command]
#[specta::specta]
fn workspace_info(state: State<'_, DesktopState>) -> Result<String, String> {
    let workspace = state
        .workspace
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    Ok(json!({
        "cwd": workspace.display().to_string(),
        "branch": detect_branch(&workspace),
        "daemon": daemon_url(),
        "version": env!("CARGO_PKG_VERSION"),
        "commit": fcode_protocol::BUILD_COMMIT,
        "platform": std::env::consts::OS,
    })
    .to_string())
}

#[tauri::command]
#[specta::specta]
fn set_workspace(state: State<'_, DesktopState>, path: String) -> Result<String, String> {
    let path = dunce::canonicalize(&path).map_err(|error| format!("workspace: {error}"))?;
    if !path.is_dir() {
        return Err("workspace must be a directory".to_string());
    }
    *state.workspace.lock().map_err(|error| error.to_string())? = path.clone();
    remember_workspace(&path);
    Ok(json!({
        "cwd": path.display().to_string(),
        "branch": detect_branch(&path)
    })
    .to_string())
}

fn git_command() -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command.env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn sanitize_clone_name(value: &str) -> Result<String, String> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        || value == "."
        || value == ".."
    {
        return Err("folder name must be 1..=64 [A-Za-z0-9._-] characters".to_string());
    }
    Ok(value.to_string())
}

#[tauri::command]
#[specta::specta]
fn clone_repo(url: String, parent: String, name: String) -> Result<String, String> {
    let url = url.trim();
    if url.contains(char::is_whitespace) {
        return Err("repository URL must not contain whitespace".to_string());
    }
    let parsed = reqwest::Url::parse(url).map_err(|error| format!("repository URL: {error}"))?;
    if parsed.scheme() != "https" {
        return Err("repository URL must use https://".to_string());
    }
    validate_network_host(&parsed, false)?;
    let parent =
        dunce::canonicalize(parent.trim()).map_err(|error| format!("parent folder: {error}"))?;
    if !parent.is_dir() {
        return Err("parent folder must be a directory".to_string());
    }
    let derived = url
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("repository")
        .trim_end_matches(".git")
        .to_string();
    let name = if name.trim().is_empty() {
        sanitize_clone_name(&derived)?
    } else {
        sanitize_clone_name(name.trim())?
    };
    let destination = parent.join(&name);
    if destination.exists() {
        return Err(format!("{} already exists", destination.display()));
    }
    let output = git_command()
        .args(["clone", "--quiet", "--"])
        .arg(url)
        .arg(&destination)
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "git clone failed: {}",
            stderr.chars().take(400).collect::<String>()
        ));
    }
    Ok(destination.display().to_string())
}

/// Create a worktree at an explicit destination using a validated branch
/// name. Arguments are passed to git directly (never through a shell).
#[tauri::command]
#[specta::specta]
fn create_worktree_at(repository: String, branch: String, path: String) -> Result<String, String> {
    let branch = branch.trim().to_string();
    if branch.is_empty()
        || branch.len() > 200
        || branch.starts_with('-')
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.ends_with('.')
        || branch.ends_with(".lock")
        || branch.contains("..")
        || branch.contains("//")
        || branch.contains("@{")
        || branch.contains('\\')
        || branch.contains(char::is_whitespace)
        || !branch
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/'))
    {
        return Err("invalid branch name".to_string());
    }
    let repository =
        dunce::canonicalize(repository.trim()).map_err(|error| format!("repository: {error}"))?;
    if !repository.join(".git").exists() {
        return Err("repository must contain .git".to_string());
    }
    let target = PathBuf::from(path.trim());
    if !target.is_absolute() {
        return Err("worktree target path must be absolute".to_string());
    }
    if target.exists() {
        return Err(format!("{} already exists", target.display()));
    }
    let parent = target
        .parent()
        .ok_or_else(|| "worktree target has no parent folder".to_string())?;
    let parent =
        dunce::canonicalize(parent).map_err(|error| format!("worktree parent folder: {error}"))?;
    if !parent.is_dir() {
        return Err("worktree parent must be a directory".to_string());
    }
    let name = target
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .ok_or_else(|| "worktree target needs a folder name".to_string())?;
    let destination = parent.join(name);
    let output = git_command()
        .arg("-C")
        .arg(&repository)
        .args(["worktree", "add", "--quiet", "-b", &branch])
        .arg(&destination)
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "git worktree failed: {}",
            stderr.chars().take(400).collect::<String>()
        ));
    }
    Ok(destination.display().to_string())
}

#[tauri::command]
#[specta::specta]
fn create_worktree(repository: String, name: String) -> Result<String, String> {
    let name = name.trim().to_ascii_lowercase();
    if name.is_empty()
        || name.len() > 40
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err("worktree name must be 1..=40 [a-z0-9-] characters".to_string());
    }
    let repository =
        dunce::canonicalize(repository.trim()).map_err(|error| format!("repository: {error}"))?;
    if !repository.join(".git").exists() {
        return Err("repository must contain .git".to_string());
    }
    let repo_name = repository
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "repo".to_string());
    let parent = repository
        .parent()
        .ok_or_else(|| "repository has no parent folder".to_string())?;
    let destination = parent.join(format!("{repo_name}-wt-{name}"));
    if destination.exists() {
        return Err(format!("{} already exists", destination.display()));
    }
    let output = git_command()
        .arg("-C")
        .arg(&repository)
        .args(["worktree", "add", "--quiet", "-b", &format!("fcode/{name}")])
        .arg(&destination)
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "git worktree failed: {}",
            stderr.chars().take(400).collect::<String>()
        ));
    }
    Ok(destination.display().to_string())
}

// ---------------------------------------------------------------------------
// Native window geometry: persistent bounds, maximized first launch, titles.
// ---------------------------------------------------------------------------

/// Hard size floor mirroring `minWidth`/`minHeight` in `tauri.conf.json`.
const MIN_WINDOW_WIDTH: u32 = 960;
const MIN_WINDOW_HEIGHT: u32 = 640;

/// Debounce for live `Resized`/`Moved` saves. `CloseRequested` always writes
/// the final state, so the last geometry is never lost to the throttle.
const WINDOW_STATE_SAVE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(400);

/// Persisted geometry of the main window, stored in `window-state.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
struct WindowBoundsState {
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    maximized: bool,
}

fn window_state_path() -> PathBuf {
    data_dir().join("window-state.json")
}

fn load_window_bounds() -> Option<WindowBoundsState> {
    let text = std::fs::read_to_string(window_state_path()).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write the geometry atomically: temp file first, then rename into place so
/// a crash can never leave a half-written `window-state.json` behind.
fn save_window_bounds(bounds: &WindowBoundsState) {
    let dir = data_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(text) = serde_json::to_string_pretty(bounds) else {
        return;
    };
    let tmp = dir.join("window-state.json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, window_state_path());
    }
}

/// Pick the monitor a saved window belonged to: the one holding its center,
/// falling back to the primary monitor when the desktop layout changed.
fn pick_monitor<'a>(
    saved: &WindowBoundsState,
    width: u32,
    height: u32,
    monitors: &'a [(i32, i32, u32, u32)],
) -> Option<&'a (i32, i32, u32, u32)> {
    let center_x = saved.x.saturating_add((width / 2) as i32);
    let center_y = saved.y.saturating_add((height / 2) as i32);
    monitors
        .iter()
        .find(|(mx, my, mw, mh)| {
            center_x >= *mx
                && center_x < mx.saturating_add(*mw as i32)
                && center_y >= *my
                && center_y < my.saturating_add(*mh as i32)
        })
        .or_else(|| monitors.first())
}

/// Clamp a saved rectangle into one available monitor so the window can never
/// spawn off-screen when monitors changed between sessions. Sizes stay at or
/// above the config minimums and inside the chosen monitor where possible.
fn clamp_bounds(
    saved: &WindowBoundsState,
    monitors: &[(i32, i32, u32, u32)],
) -> (i32, i32, u32, u32) {
    let width = saved.width.max(MIN_WINDOW_WIDTH);
    let height = saved.height.max(MIN_WINDOW_HEIGHT);
    let Some(&(mx, my, mw, mh)) = pick_monitor(saved, width, height, monitors) else {
        return (saved.x, saved.y, width, height);
    };
    let width = width.min(mw.max(MIN_WINDOW_WIDTH));
    let height = height.min(mh.max(MIN_WINDOW_HEIGHT));
    let max_x = mx + mw.saturating_sub(width) as i32;
    let max_y = my + mh.saturating_sub(height) as i32;
    (
        saved.x.clamp(mx, max_x),
        saved.y.clamp(my, max_y),
        width,
        height,
    )
}

/// Snapshot the live geometry of the main window.
fn snapshot_window_bounds(window: &tauri::WebviewWindow) -> Option<WindowBoundsState> {
    let size = window.inner_size().ok()?;
    let position = window.outer_position().ok()?;
    Some(WindowBoundsState {
        width: size.width.max(MIN_WINDOW_WIDTH),
        height: size.height.max(MIN_WINDOW_HEIGHT),
        x: position.x,
        y: position.y,
        maximized: window.is_maximized().unwrap_or(false),
    })
}

/// Apply the persisted geometry, or maximize on first launch. The saved
/// position and size are clamped into an available monitor first, so a
/// changed desktop layout can never place the window off-screen.
fn restore_window_bounds(window: &tauri::WebviewWindow) {
    let Some(saved) = load_window_bounds() else {
        // First launch: the window starts maximized.
        let _ = window.maximize();
        return;
    };
    let monitors: Vec<(i32, i32, u32, u32)> = window
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|monitor| {
            let position = monitor.position();
            let size = monitor.size();
            (position.x, position.y, size.width, size.height)
        })
        .collect();
    let (x, y, width, height) = clamp_bounds(&saved, &monitors);
    // `tauri.conf.json` starts the window maximized; restore the normal
    // geometry first, then maximize again when that was the saved state.
    let _ = window.unmaximize();
    let _ = window.set_size(tauri::PhysicalSize::new(width, height));
    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
    if saved.maximized {
        let _ = window.maximize();
    }
}

/// Persist geometry changes: throttled on resize/move, final on close.
fn watch_window_bounds(window: &tauri::WebviewWindow) {
    let watched = window.clone();
    let last_save: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    window.on_window_event(move |event| match event {
        WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
            let now = std::time::Instant::now();
            let mut last = last_save
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if last
                .is_some_and(|saved_at| now.duration_since(saved_at) < WINDOW_STATE_SAVE_INTERVAL)
            {
                return;
            }
            *last = Some(now);
            if let Some(bounds) = snapshot_window_bounds(&watched) {
                save_window_bounds(&bounds);
            }
        }
        WindowEvent::CloseRequested { .. } => {
            if let Some(bounds) = snapshot_window_bounds(&watched) {
                save_window_bounds(&bounds);
            }
        }
        _ => {}
    });
}

#[tauri::command]
#[specta::specta]
fn set_window_title(app: AppHandle, title: String) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or("main window is not available")?;
    window
        .set_title(title.trim())
        .map_err(|error| error.to_string())
}

/// Repack RGBA pixels into contiguous `width * 4` rows. Accepts tightly packed
/// buffers and row-padded buffers whose length is a multiple of `height`.
fn pack_clipboard_rgba(width: usize, height: usize, bytes: &[u8]) -> Option<Vec<u8>> {
    let row_bytes = width.checked_mul(4)?;
    let expected = row_bytes.checked_mul(height)?;
    if bytes.len() == expected {
        return Some(bytes.to_vec());
    }
    if height == 0 || !bytes.len().is_multiple_of(height) {
        return None;
    }
    let stride = bytes.len() / height;
    if stride < row_bytes {
        return None;
    }
    let mut packed = Vec::with_capacity(expected);
    for row in 0..height {
        let start = row.checked_mul(stride)?;
        let end = start.checked_add(row_bytes)?;
        let source = bytes.get(start..end)?;
        packed.extend_from_slice(source);
    }
    Some(packed)
}

/// Read an image from the native OS clipboard and return it as a PNG data URL.
///
/// Clipboard access is best-effort: a missing clipboard, non-image content or
/// a headless environment returns `None` instead of surfacing an error.
#[tauri::command]
#[specta::specta]
fn read_clipboard_image() -> Result<Option<ClipboardImage>, String> {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(_) => return Ok(None),
    };
    let image = match clipboard.get_image() {
        Ok(image) => image,
        Err(_) => return Ok(None),
    };
    let width = u32::try_from(image.width).map_err(|error| error.to_string())?;
    let height = u32::try_from(image.height).map_err(|error| error.to_string())?;
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        eprintln!("fcode clipboard image rejected: dimensions {width}x{height} exceed limits");
        return Ok(None);
    }
    // arboard's Windows backends return tightly packed RGBA, but some
    // clipboard providers hand back DIB rows padded to a wider stride. Repack
    // row-by-row instead of rejecting a valid screenshot; fail closed when the
    // byte length cannot describe a full RGBA image.
    let packed = match pack_clipboard_rgba(width as usize, height as usize, image.bytes.as_ref()) {
        Some(bytes) => bytes,
        None => {
            eprintln!(
                "fcode clipboard image rejected: {} bytes do not match {}x{} RGBA",
                image.bytes.len(),
                width,
                height
            );
            return Ok(None);
        }
    };
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|error| format!("clipboard PNG header: {error}"))?;
        writer
            .write_image_data(&packed)
            .map_err(|error| format!("clipboard PNG encode: {error}"))?;
    }
    if png_bytes.len() > 8 * 1024 * 1024 {
        return Err("clipboard image exceeds the 8 MiB attachment limit".to_string());
    }
    let size_bytes = u32::try_from(png_bytes.len()).unwrap_or(u32::MAX);
    Ok(Some(ClipboardImage {
        name: format!("clipboard-{width}x{height}.png"),
        mime_type: "image/png".to_string(),
        data_base64: base64_encode(&png_bytes),
        width,
        height,
        size_bytes,
    }))
}

/// Read a local image file (e.g. from native drag-and-drop) as a base64
/// attachment without decoding it; PNG/GIF dimensions are parsed from headers.
#[tauri::command]
#[specta::specta]
fn read_image_path(path: String) -> Result<Option<ClipboardImage>, String> {
    let path = std::path::PathBuf::from(path);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(_) => return Ok(None),
    };
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("image exceeds the 8 MiB attachment limit".to_string());
    }
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime_type = match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return Ok(None),
    };
    let mut width = 0u32;
    let mut height = 0u32;
    if mime_type == "image/png" && bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    } else if mime_type == "image/gif"
        && bytes.len() >= 10
        && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"))
    {
        width = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        height = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
    }
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("image")
        .to_string();
    let size_bytes = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    Ok(Some(ClipboardImage {
        name,
        mime_type: mime_type.to_string(),
        data_base64: base64_encode(&bytes),
        width,
        height,
        size_bytes,
    }))
}

#[tauri::command]
#[specta::specta]
fn spawn_shell(
    app: AppHandle,
    state: State<'_, DesktopState>,
    window_label: String,
) -> Result<(), String> {
    let window_label = if window_label.trim().is_empty() {
        "main".to_string()
    } else {
        window_label
    };
    if state
        .pty
        .lock()
        .map_err(|error| error.to_string())?
        .contains_key(&window_label)
    {
        return Ok(());
    }
    let cwd = state
        .workspace
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 18,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| error.to_string())?;
    // Only a fixed shell may be launched; callers cannot inject a path.
    // The environment is rebuilt instead of inherited so provider keys and
    // other user secrets never reach the terminal process.
    #[cfg(target_os = "linux")]
    let mut command = {
        let helper = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|parent| parent.join("fcode-daemon")))
            .filter(|path| path.exists())
            .ok_or_else(|| {
                "sandbox helper fcode-daemon is not installed next to the desktop app".to_string()
            })?;
        let mut command = CommandBuilder::new(helper);
        command.args([
            "sandbox-exec",
            cwd.to_str().unwrap_or_default(),
            "--",
            "bash",
        ]);
        command
    };
    #[cfg(not(target_os = "linux"))]
    let mut command = if cfg!(windows) {
        let sysroot = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("WINDIR"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let exe = sysroot
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        let mut cmd = CommandBuilder::new(exe);
        cmd.arg("-NoProfile");
        cmd
    } else {
        CommandBuilder::new("/bin/bash")
    };
    command.cwd(&cwd);
    command.env_clear();
    // Rebuild a minimal, non-secret environment. Windows PowerShell needs the
    // system roots and profile folders; Linux needs locale and XDG paths.
    for key in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "USERNAME",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LC_ALL",
        "TERM",
        "SystemRoot",
        "SystemDrive",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "APPDATA",
        "LOCALAPPDATA",
        "HOMEDRIVE",
        "HOMEPATH",
        "PSModulePath",
        "XDG_RUNTIME_DIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "TEMP",
        "TMP",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command.env("TERM", "xterm-256color");
    command.env(
        "LANG",
        std::env::var("LANG").unwrap_or_else(|_| "C.UTF-8".to_string()),
    );
    let pty_tmp = data_dir().join("tmp");
    let _ = std::fs::create_dir_all(&pty_tmp);
    command.env("TMPDIR", &pty_tmp);
    command.env("TEMP", &pty_tmp);
    command.env("TMP", &pty_tmp);
    command.env("GIT_TERMINAL_PROMPT", "0");
    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| error.to_string())?;
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| error.to_string())?;
    let mut writer = pair
        .master
        .take_writer()
        .map_err(|error| error.to_string())?;
    let (tx, rx) = sync_channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        for chunk in rx {
            if writer.write_all(&chunk).is_err() {
                break;
            }
            let _ = writer.flush();
        }
    });
    let reader_label = window_label.clone();
    let reader = std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let text = String::from_utf8_lossy(&buffer[..n]).to_string();
                    let target = app.get_webview_window(&reader_label);
                    match target {
                        Some(window) => {
                            let _ = window.emit("pty-output", PtyOutput(text));
                        }
                        None => {
                            let _ = app.emit("pty-output", PtyOutput(text));
                        }
                    }
                }
            }
        }
    });
    state
        .pty
        .lock()
        .map_err(|error| error.to_string())?
        .insert(
            window_label,
            PtyState {
                _master: pair.master,
                child,
                writer: tx,
                reader: Some(reader),
            },
        );
    Ok(())
}

#[tauri::command]
#[specta::specta]
fn write_shell(
    state: State<'_, DesktopState>,
    window_label: String,
    data: String,
) -> Result<(), String> {
    let window_label = if window_label.trim().is_empty() {
        "main".to_string()
    } else {
        window_label
    };
    let guard = state.pty.lock().map_err(|error| error.to_string())?;
    let pty = guard.get(&window_label).ok_or("terminal is not running")?;
    pty.writer
        .try_send(data.into_bytes())
        .map_err(|_| "terminal input is full; drop some output and retry".to_string())
}

#[tauri::command]
#[specta::specta]
fn list_files(state: State<'_, DesktopState>, prefix: String) -> Result<String, String> {
    let root = state
        .workspace
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    let mut files = Vec::new();
    let walker = WalkBuilder::new(&root)
        .standard_filters(true)
        .max_depth(Some(8))
        .build();
    for entry in walker.flatten() {
        if files.len() >= 200 {
            break;
        }
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let relative = path
            .strip_prefix(&root)
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| path.display().to_string());
        if relative
            .split(['/', '\\'])
            .any(|part| matches!(part, ".git" | "target" | "node_modules"))
        {
            continue;
        }
        if prefix.is_empty()
            || relative
                .to_ascii_lowercase()
                .contains(&prefix.to_ascii_lowercase())
        {
            files.push(relative);
        }
    }
    files.sort();
    serde_json::to_string(&files).map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn daemon_log_tail(lines: u32) -> Result<String, String> {
    let path = data_dir().join("daemon.log");
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let tail = text
        .lines()
        .rev()
        .take(usize::try_from(lines).unwrap_or(120))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n");
    Ok(tail)
}

#[tauri::command]
#[specta::specta]
async fn add_custom_provider(
    name: String,
    base_url: String,
    api_key_env: String,
    models: String,
    image_models: String,
    wire: String,
) -> Result<String, String> {
    if name.is_empty()
        || name.len() > 48
        || !name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
        })
    {
        return Err("provider name must be lowercase [a-z0-9_-], 1..=48 bytes".to_string());
    }
    let parsed = reqwest::Url::parse(&base_url).map_err(|error| format!("base URL: {error}"))?;
    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err("base URL must be https, or loopback http".to_string());
    }
    let host = parsed
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']']);
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "::1");
    if parsed.scheme() == "http" && !loopback {
        return Err("http is only allowed for loopback providers".to_string());
    }
    validate_network_host(&parsed, loopback)?;
    if !matches!(
        wire.as_str(),
        "openai_chat" | "openai_responses" | "anthropic_messages" | "gemini_native"
    ) {
        return Err(
            "wire must be openai_chat, openai_responses, anthropic_messages, or gemini_native"
                .to_string(),
        );
    }
    if api_key_env.is_empty() {
        if !loopback {
            return Err("api key env is required for a remote provider".to_string());
        }
    } else if !api_key_env
        .bytes()
        .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err("api key env must be an uppercase environment variable name".to_string());
    }
    let parse_models = |value: &str| -> Vec<String> {
        value
            .split(',')
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(str::to_string)
            .collect()
    };
    let chat_models = parse_models(&models);
    if chat_models.is_empty() {
        return Err("at least one chat model is required".to_string());
    }
    let path = provider_config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut document = if path.exists() {
        let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
        text.parse::<toml::Value>()
            .map_err(|error| error.to_string())?
    } else {
        toml::Value::Table(toml::map::Map::new())
    };
    let root = document
        .as_table_mut()
        .ok_or("providers.toml root must be a table")?;
    let providers = root
        .entry("providers")
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
        .as_table_mut()
        .ok_or("providers must be a table")?;
    let mut entry = toml::map::Map::new();
    entry.insert("base_url".to_string(), toml::Value::String(base_url));
    entry.insert("wire".to_string(), toml::Value::String(wire));
    if !api_key_env.is_empty() {
        entry.insert("api_key_env".to_string(), toml::Value::String(api_key_env));
    }
    entry.insert(
        "chat_models".to_string(),
        toml::Value::Array(
            chat_models
                .iter()
                .map(|model| toml::Value::String(model.clone()))
                .collect(),
        ),
    );
    entry.insert(
        "image_models".to_string(),
        toml::Value::Array(
            parse_models(&image_models)
                .into_iter()
                .map(toml::Value::String)
                .collect(),
        ),
    );
    providers.insert(name.clone(), toml::Value::Table(entry));
    let text = toml::to_string_pretty(&document).map_err(|error| error.to_string())?;
    let tmp = path.with_extension("toml.tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp).map_err(|error| error.to_string())?;
        file.write_all(text.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|error| error.to_string())?;
    if let Ok(http) = client() {
        let _ = http
            .post(format!("{}/api/v1/providers/reload", daemon_url()))
            .json(&json!({}))
            .send()
            .await;
    }
    Ok(format!(
        "saved {} and reloaded daemon providers",
        path.display()
    ))
}

fn canonical_workspace_path(workspace: &Path, cwd: Option<&str>) -> Result<PathBuf, String> {
    let canonical_workspace = dunce::canonicalize(workspace)
        .map_err(|error| format!("workspace path is not accessible: {error}"))?;
    if !canonical_workspace.is_dir() {
        return Err("workspace must be a directory".to_string());
    }
    if let Some(raw) = cwd.map(str::trim).filter(|value| !value.is_empty()) {
        let canonical = dunce::canonicalize(raw)
            .map_err(|error| format!("workspace path is not accessible: {error}"))?;
        if canonical != canonical_workspace {
            return Err("workspace path does not match the active workspace".to_string());
        }
    }
    Ok(canonical_workspace)
}

fn ensure_config_dir(base: &Path, segments: &[&str]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(base).map_err(|error| error.to_string())?;
    let canonical_base = dunce::canonicalize(base).map_err(|error| error.to_string())?;
    let mut current = canonical_base.clone();
    for segment in segments {
        current.push(segment);
        std::fs::create_dir_all(&current).map_err(|error| error.to_string())?;
        let canonical = dunce::canonicalize(&current).map_err(|error| error.to_string())?;
        if !canonical.starts_with(&canonical_base) {
            return Err(format!(
                "refusing to open path outside {}",
                canonical_base.display()
            ));
        }
        current = canonical;
    }
    Ok(current)
}

fn ensure_config_file(
    base: &Path,
    file_name: &str,
    default_content: &str,
) -> Result<PathBuf, String> {
    let directory = ensure_config_dir(base, &[])?;
    let path = directory.join(file_name);
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) => {
            let canonical = dunce::canonicalize(&path)
                .map_err(|error| format!("invalid config path: {error}"))?;
            if !canonical.starts_with(&directory) {
                return Err(format!(
                    "refusing to open path outside {}",
                    directory.display()
                ));
            }
            if metadata.is_dir() || !canonical.is_file() {
                return Err("config path is not a regular file".to_string());
            }
            Ok(canonical)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&path)
                .map_err(|error| format!("cannot create config file: {error}"))?;
            file.write_all(default_content.as_bytes())
                .map_err(|error| error.to_string())?;
            Ok(path)
        }
        Err(error) => Err(format!("cannot inspect config path: {error}")),
    }
}

/// Resolve an allowlisted raw-config file or folder for one-click opening.
///
/// Paths are derived only from fixed config/data roots (or the active
/// canonical workspace), never from daemon-supplied path strings or arbitrary
/// renderer-provided directories.
fn daemon_data_dir() -> PathBuf {
    if let Ok(explicit) = std::env::var("FCODE_DATA_DIR") {
        if !explicit.is_empty() {
            return PathBuf::from(explicit);
        }
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local")
        .join("share")
        .join("fcode")
}

fn resolve_config_target(
    workspace: &Path,
    kind: &str,
    cwd: Option<&str>,
) -> Result<PathBuf, String> {
    let config = fcode_provider::config_store::config_dir();
    match kind {
        "mcp_file" => {
            ensure_config_file(&daemon_data_dir(), "mcp.json", "{\n  \"servers\": []\n}\n")
        }
        "mcp_folder" => ensure_config_dir(&daemon_data_dir(), &[]),
        "plugins_file" => ensure_config_file(&config, "plugins.json", "{\n  \"plugins\": {}\n}\n"),
        "providers_file" => ensure_config_file(&config, "providers.toml", "[providers]\n"),
        "skills_global" => ensure_config_dir(&config, &["skills"]),
        "plugins_global" => ensure_config_dir(&config, &["plugins"]),
        "skills_workspace" => {
            let workspace = canonical_workspace_path(workspace, cwd)?;
            ensure_config_dir(&workspace, &[".fcode", "skills"])
        }
        "plugins_workspace" => {
            let workspace = canonical_workspace_path(workspace, cwd)?;
            ensure_config_dir(&workspace, &[".fcode", "plugins"])
        }
        "config_folder" => ensure_config_dir(&config, &[]),
        other => Err(format!("unsupported config target `{other}`")),
    }
}

/// Open a validated external http(s) or mailto URL with the host browser.
/// The URL is passed as a single argument (never through a shell) and its
/// scheme is restricted so a compromised WebView cannot launch local files.
#[tauri::command]
#[specta::specta]
fn open_external_url(url: String) -> Result<String, String> {
    let raw = url.trim();
    if raw.is_empty() || raw.len() > 2048 {
        return Err("URL is empty or too long".to_string());
    }
    if raw
        .bytes()
        .any(|b| b.is_ascii_control() || matches!(b, b'"' | b'\'' | b'`' | b'\\'))
    {
        return Err("URL contains control characters or unsupported escaping".to_string());
    }
    let allowed = if raw.to_ascii_lowercase().starts_with("mailto:") {
        raw.contains('@')
    } else {
        reqwest::Url::parse(raw).is_ok_and(|parsed| {
            matches!(parsed.scheme(), "http" | "https")
                && parsed.host_str().is_some()
                && parsed.username().is_empty()
                && parsed.password().is_none()
        })
    };
    if !allowed {
        return Err("only http(s) and mailto URLs may be opened externally".to_string());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", raw])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| format!("cannot open URL: {error}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-u", raw])
            .spawn()
            .map_err(|error| format!("cannot open URL: {error}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(raw)
            .spawn()
            .map_err(|error| format!("cannot open URL: {error}"))?;
    }
    Ok(raw.to_string())
}

fn open_path_in_os(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("explorer.exe")
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| format!("cannot open path: {error}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|error| format!("cannot open path: {error}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|error| format!("cannot open path: {error}"))?;
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
async fn open_config_path(
    state: State<'_, DesktopState>,
    kind: String,
    cwd: Option<String>,
) -> Result<String, String> {
    let workspace = state
        .workspace
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    let path = resolve_config_target(&workspace, &kind, cwd.as_deref())?;
    open_path_in_os(&path)?;
    Ok(path.display().to_string())
}

/// Resolve a project folder for the host opener. Empty input reuses the
/// active workspace; any other path must be absolute, canonical, and a
/// directory. No daemon-supplied or relative path is ever trusted.
fn canonical_project_dir(path: &str, active_workspace: &Path) -> Result<PathBuf, String> {
    let trimmed = path.trim();
    let raw = if trimmed.is_empty() {
        active_workspace.to_path_buf()
    } else {
        let candidate = PathBuf::from(trimmed);
        if !candidate.is_absolute() {
            return Err("project path must be absolute".to_string());
        }
        candidate
    };
    let canonical = dunce::canonicalize(&raw)
        .map_err(|error| format!("project path is not accessible: {error}"))?;
    if !canonical.is_dir() {
        return Err("project path must be a directory".to_string());
    }
    Ok(canonical)
}

#[cfg(windows)]
fn parse_wsl_unc(path: &str) -> Option<(String, String)> {
    let normalized = fcode_protocol::normalize_display_path(path);
    let rest = normalized.strip_prefix("wsl://")?;
    let (distro, tail) = rest.split_once('/').unwrap_or((rest, ""));
    if distro.is_empty() {
        return None;
    }
    let posix = if tail.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", tail.trim_start_matches('/'))
    };
    Some((distro.to_string(), posix))
}

fn spawn_project_terminal(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        use std::process::Command;
        let display = path.display().to_string();
        if let Some((distro, posix)) = parse_wsl_unc(&display) {
            let status = Command::new("wsl.exe")
                .args(["-d", &distro, "--cd", &posix])
                .creation_flags(CREATE_NEW_CONSOLE)
                .spawn();
            if status.is_ok() {
                return Ok(());
            }
        }
        if Command::new("wt.exe")
            .arg("-d")
            .arg(&display)
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
        let quoted = display.replace('\'', "''");
        Command::new(windows_powershell_exe())
            .args([
                "-NoExit",
                "-NoProfile",
                "-Command",
                &format!("Set-Location -LiteralPath '{quoted}'"),
            ])
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
            .map_err(|error| format!("cannot open terminal: {error}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-a")
            .arg("Terminal")
            .arg(path)
            .spawn()
            .map_err(|error| format!("cannot open terminal: {error}"))?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::process::Command;
        let quoted = path.display().to_string().replace('\'', "'\\''");
        let shell_cmd = format!("cd '{quoted}' && exec ${{SHELL:-sh}}");
        let mut attempts: Vec<Command> = Vec::new();
        for program in ["x-terminal-emulator", "xterm"] {
            let mut cmd = Command::new(program);
            cmd.args(["-e", "sh", "-lc"]).arg(&shell_cmd);
            attempts.push(cmd);
        }
        let mut gnome = Command::new("gnome-terminal");
        gnome.arg("--working-directory").arg(path);
        attempts.push(gnome);
        let mut konsole = Command::new("konsole");
        konsole.arg("--workdir").arg(path);
        attempts.push(konsole);
        for mut command in attempts {
            if command.spawn().is_ok() {
                return Ok(());
            }
        }
        Err("no terminal emulator found".to_string())
    }
}

#[tauri::command]
#[specta::specta]
fn open_project_folder(state: State<'_, DesktopState>, path: String) -> Result<String, String> {
    let workspace = state
        .workspace
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    let dir = canonical_project_dir(&path, &workspace)?;
    open_path_in_os(&dir)?;
    Ok(dir.display().to_string())
}

#[tauri::command]
#[specta::specta]
fn open_project_terminal(state: State<'_, DesktopState>, path: String) -> Result<String, String> {
    let workspace = state
        .workspace
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    let dir = canonical_project_dir(&path, &workspace)?;
    spawn_project_terminal(&dir)?;
    Ok(dir.display().to_string())
}

fn restore_state_path() -> PathBuf {
    data_dir().join("restore-state.json")
}

fn read_restore_state() -> Value {
    std::fs::read_to_string(restore_state_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn write_restore_state(value: &Value) -> Result<(), String> {
    let dir = data_dir();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    let tmp = dir.join("restore-state.json.tmp");
    std::fs::write(&tmp, text).map_err(|error| error.to_string())?;
    if std::fs::rename(&tmp, restore_state_path()).is_err() {
        let _ = std::fs::remove_file(restore_state_path());
        std::fs::rename(&tmp, restore_state_path()).map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
fn get_restore_state() -> Result<String, String> {
    Ok(read_restore_state().to_string())
}

#[tauri::command]
#[specta::specta]
fn acknowledge_update_launch() -> Result<(), String> {
    let mut state = read_restore_state();
    if let Some(object) = state.as_object_mut() {
        object.remove("just_updated_from");
    }
    write_restore_state(&state)
}

#[tauri::command]
#[specta::specta]
fn window_context(state: State<'_, DesktopState>, window_label: String) -> Result<String, String> {
    let label = if window_label.trim().is_empty() {
        "main".to_string()
    } else {
        window_label
    };
    let route = state
        .window_routes
        .lock()
        .map_err(|error| error.to_string())?
        .remove(&label)
        .unwrap_or_else(|| "{}".to_string());
    Ok(route)
}

#[tauri::command]
#[specta::specta]
fn open_new_window(
    app: AppHandle,
    state: State<'_, DesktopState>,
    cwd: Option<String>,
    session_id: Option<String>,
) -> Result<String, String> {
    let label = loop {
        let sequence = state.next_window_id.fetch_add(1, Ordering::SeqCst);
        let candidate = format!("window-{sequence}");
        if app.get_webview_window(&candidate).is_none() {
            break candidate;
        }
    };
    let route = json!({
        "cwd": cwd.filter(|value| !value.trim().is_empty()),
        "session_id": session_id.filter(|value| !value.trim().is_empty()),
    })
    .to_string();
    state
        .window_routes
        .lock()
        .map_err(|error| error.to_string())?
        .insert(label.clone(), route);
    let window = match WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("index.html".into()))
        .title("fcode")
        .inner_size(1440.0, 900.0)
        .min_inner_size(960.0, 640.0)
        .build()
    {
        Ok(window) => window,
        Err(error) => {
            if let Ok(mut routes) = state.window_routes.lock() {
                routes.remove(&label);
            }
            return Err(format!("cannot open new window: {error}"));
        }
    };
    let cleanup_app = app.clone();
    let cleanup_label = label.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let state = cleanup_app.state::<DesktopState>();
            if let Ok(mut sessions) = state.pty.lock() {
                sessions.remove(&cleanup_label);
            }
            if let Ok(mut routes) = state.window_routes.lock() {
                routes.remove(&cleanup_label);
            };
        }
    });
    Ok(label)
}

/// Validate that a staged update path points at a file inside the fixed
/// per-profile updates staging folder.
fn validate_staged_update_path(path: &str) -> Result<PathBuf, String> {
    let candidate = dunce::canonicalize(path.trim())
        .map_err(|error| format!("staged update is not accessible: {error}"))?;
    if !candidate.is_file() {
        return Err("staged update must be a file".to_string());
    }
    let mut staging_roots = vec![data_dir().join("updates")];
    // Legacy stable daemon staging location stays readable only for the stable
    // profile; dev/rc profiles cannot install assets from another profile.
    if fcode_protocol::profile::active_profile() == fcode_protocol::profile::Profile::Stable {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            staging_roots.push(
                PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("fcode")
                    .join("updates"),
            );
        }
    }
    let inside_staging = staging_roots
        .iter()
        .any(|staging| dunce::canonicalize(staging).is_ok_and(|root| candidate.starts_with(&root)));
    if !inside_staging {
        return Err("staged update must be a file inside the update staging folder".to_string());
    }
    Ok(candidate)
}

/// Launch a SHA256-verified update asset staged by the daemon inside the
/// fixed data-directory `updates/` folder. Rejects any path outside that
/// folder so a compromised renderer cannot execute arbitrary files.
#[tauri::command]
#[specta::specta]
fn install_staged_update(path: String) -> Result<String, String> {
    let candidate = validate_staged_update_path(&path)?;
    #[cfg(windows)]
    {
        let extension = candidate
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if extension != "exe" {
            return Err("Windows staged updates must be an .exe installer".to_string());
        }
        std::process::Command::new(&candidate)
            .arg("/S")
            .spawn()
            .map_err(|error| format!("cannot launch update installer: {error}"))?;
    }
    #[cfg(not(windows))]
    {
        open_path_in_os(&candidate)?;
    }
    Ok(candidate.display().to_string())
}

fn merge_restore_state(
    restore_json: &str,
    bounds: Option<WindowBoundsState>,
    just_updated_from: Option<&str>,
) -> Result<(), String> {
    if restore_json.len() > 128 * 1024 {
        return Err("restore state payload is too large".to_string());
    }
    let payload: Value = if restore_json.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(restore_json).map_err(|error| format!("restore state: {error}"))?
    };
    let mut state = read_restore_state();
    let Some(object) = state.as_object_mut() else {
        return Err("restore state is not a JSON object".to_string());
    };
    if let Some(workspaces) = payload.get("workspaces").and_then(Value::as_array) {
        let trimmed = workspaces
            .iter()
            .filter_map(|entry| {
                let entry = entry.as_object()?;
                let path = entry.get("path")?.as_str()?;
                if path.trim().is_empty() || path.len() > 4096 {
                    return None;
                }
                Some(json!({
                    "path": path,
                    "name": entry.get("name").and_then(Value::as_str).unwrap_or("").chars().take(120).collect::<String>(),
                    "pinned": entry.get("pinned").and_then(Value::as_bool).unwrap_or(false),
                    "lastUsed": entry.get("lastUsed").and_then(Value::as_u64).unwrap_or(0),
                }))
            })
            .take(12)
            .collect::<Vec<_>>();
        object.insert("workspaces".to_string(), Value::Array(trimmed));
    }
    if let Some(session_id) = payload
        .get("active_session_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 128)
    {
        object.insert(
            "active_session_id".to_string(),
            Value::String(session_id.to_string()),
        );
    }
    if let Some(locale) = payload
        .get("locale")
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "en" | "tr"))
    {
        tray::set_locale(locale);
        object.insert("locale".to_string(), Value::String(locale.to_string()));
    }
    if let Some(theme) = payload
        .get("theme")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 64)
    {
        object.insert("theme".to_string(), Value::String(theme.to_string()));
    }
    if let Some(bounds) = bounds {
        save_window_bounds(&bounds);
        object.insert(
            "bounds".to_string(),
            serde_json::to_value(bounds).map_err(|error| error.to_string())?,
        );
    }
    if let Some(previous) = just_updated_from {
        object.insert(
            "just_updated_from".to_string(),
            Value::String(previous.to_string()),
        );
    }
    write_restore_state(&state)
}

#[cfg(windows)]
fn write_relaunch_trampoline(
    installer: &Path,
    exe: &Path,
    desktop_pid: u32,
) -> Result<PathBuf, String> {
    use std::os::windows::process::CommandExt;
    let dir = data_dir().join("updates");
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let script = dir.join("relaunch-update.ps1");
    let contents = r#"param(
  [Parameter(Mandatory=$true)][string]$Installer,
  [Parameter(Mandatory=$true)][string]$Exe,
  [Parameter(Mandatory=$true)][int]$ProcessId
)
$deadline = (Get-Date).AddSeconds(30)
while ((Get-Date) -lt $deadline) {
  $running = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
  if (-not $running) { break }
  Start-Sleep -Milliseconds 250
}
Start-Sleep -Milliseconds 400
try { Start-Process -FilePath $Installer -ArgumentList '/S' -Wait -PassThru | Out-Null } catch { }
if (Test-Path -LiteralPath $Exe) { Start-Process -FilePath $Exe | Out-Null }
"#;
    std::fs::write(&script, contents).map_err(|error| error.to_string())?;
    let mut command = std::process::Command::new(windows_powershell_exe());
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script)
        .arg("-Installer")
        .arg(installer)
        .arg("-Exe")
        .arg(exe)
        .arg("-ProcessId")
        .arg(desktop_pid.to_string())
        .creation_flags(CREATE_NO_WINDOW);
    command
        .spawn()
        .map_err(|error| format!("cannot launch update relaunch trampoline: {error}"))?;
    Ok(script)
}

#[cfg_attr(not(windows), allow(dead_code))]
async fn shutdown_daemon_for_update() {
    let daemon = daemon_url();
    let Ok(client) = reqwest::Client::builder()
        .redirect(Policy::none())
        .timeout(std::time::Duration::from_millis(1200))
        .build()
    else {
        return;
    };
    if let Ok(token) = std::fs::read_to_string(data_dir().join("updater.token")) {
        let token = token.trim().to_string();
        if !token.is_empty() {
            let _ = client
                .post(format!("{daemon}/api/v1/daemon/shutdown"))
                .header("x-fcode-updater-token", token)
                .json(&json!({ "reason": "update" }))
                .send()
                .await;
        }
    }
    for _ in 0..25 {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        let healthy = client
            .get(format!("{daemon}/healthz"))
            .send()
            .await
            .is_ok_and(|response| response.status().is_success());
        if !healthy {
            return;
        }
    }
    #[cfg(windows)]
    {
        let data = data_dir();
        if let Ok(pid) = std::fs::read_to_string(data.join("daemon.pid"))
            .map(|text| text.trim().to_string())
            .and_then(|text| text.parse::<u32>().map_err(|_| std::io::Error::other("pid")))
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            // Verify the PID still belongs to fcode-daemon.exe for this exact
            // data folder before killing it so a stale or reused PID can never
            // target another app or a daemon serving a different data folder.
            // Pass the database path in the environment so PowerShell quoting
            // can never alter or break the script.
            let script = format!(
                "$p = Get-CimInstance Win32_Process -Filter 'ProcessId = {pid}' -ErrorAction SilentlyContinue;                  if ($p -and $p.Name -eq 'fcode-daemon.exe' -and $p.CommandLine -and $p.CommandLine.IndexOf('--db', [System.StringComparison]::OrdinalIgnoreCase) -ge 0 -and $p.CommandLine.IndexOf($env:FCODE_SHUTDOWN_DB, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {{ Stop-Process -Id {pid} -Force -ErrorAction SilentlyContinue }}"
            );
            let _ = std::process::Command::new(windows_powershell_exe())
                .env("FCODE_SHUTDOWN_DB", data.join("fcode.sqlite3"))
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    &script,
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    }
}

/// Persist restore state, stop the owned daemon cleanly, and apply a verified
/// update. On Windows this launches a detached trampoline that runs the NSIS
/// installer silently and relaunches the updated app; on Linux/macOS the
/// verified artifact is opened with explicit manual instructions instead of
/// silently exiting.
#[tauri::command]
#[specta::specta]
async fn apply_update_and_restart(
    app: AppHandle,
    path: String,
    restore_json: String,
) -> Result<String, String> {
    let candidate = validate_staged_update_path(&path)?;
    let bounds = app
        .get_webview_window("main")
        .and_then(|window| snapshot_window_bounds(&window));
    #[cfg(windows)]
    {
        let extension = candidate
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if extension != "exe" {
            return Err("Windows staged updates must be an .exe installer".to_string());
        }
        let current_version = env!("CARGO_PKG_VERSION");
        merge_restore_state(&restore_json, bounds, Some(current_version))?;
        shutdown_daemon_for_update().await;
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let script = write_relaunch_trampoline(&candidate, &exe, std::process::id())?;
        let exit_app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(650));
            exit_app.exit(0);
        });
        Ok(json!({
            "ok": true,
            "restarted": true,
            "mode": "windows-nsis",
            "path": candidate.display().to_string(),
            "trampoline": script.display().to_string(),
        })
        .to_string())
    }
    #[cfg(not(windows))]
    {
        merge_restore_state(&restore_json, bounds, None)?;
        open_path_in_os(&candidate)?;
        Ok(json!({
            "ok": true,
            "restarted": false,
            "mode": "manual",
            "path": candidate.display().to_string(),
            "message": "verified update opened; follow the installer instructions and relaunch fcode",
        })
        .to_string())
    }
}

#[tauri::command]
#[specta::specta]
async fn tray_set_locale(app: AppHandle, locale: String) -> Result<(), String> {
    tray::set_locale(&locale);
    tray::notify_locale_changed(&app, &locale);
    tray::refresh_sessions_off_thread(&app).await
}

#[tauri::command]
#[specta::specta]
async fn tray_refresh(app: AppHandle) -> Result<(), String> {
    tray::refresh_sessions_off_thread(&app).await
}

#[tauri::command]
#[specta::specta]
async fn tray_session_action(
    app: AppHandle,
    action: String,
    session_id: String,
) -> Result<(), String> {
    match action.trim() {
        "open" => tray::open_session_in_desktop(&app, &session_id).await,
        "continue_tui" => tray::continue_session_in_tui(&session_id),
        _ => Err("unsupported tray session action".to_string()),
    }
}

#[tauri::command]
#[specta::specta]
fn tray_take_pending_session(window: Window) -> Option<String> {
    tray::take_pending_session(window.label())
}

#[tauri::command]
#[specta::specta]
fn tray_ack_pending_session(window: Window, expected: String) -> Result<(), String> {
    tray::ack_pending_session(window.label(), &expected);
    Ok(())
}

fn specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            daemon_health,
            daemon_get,
            daemon_post,
            daemon_patch,
            daemon_delete,
            daemon_stream,
            daemon_stream_stop,
            workspace_info,
            set_workspace,
            spawn_shell,
            write_shell,
            daemon_log_tail,
            list_files,
            add_custom_provider,
            clone_repo,
            create_worktree,
            create_worktree_at,
            set_window_title,
            read_clipboard_image,
            read_image_path,
            open_config_path,
            open_external_url,
            open_project_folder,
            open_project_terminal,
            install_staged_update,
            get_restore_state,
            acknowledge_update_launch,
            window_context,
            open_new_window,
            apply_update_and_restart,
            tray_set_locale,
            tray_refresh,
            tray_session_action,
            tray_take_pending_session,
            tray_ack_pending_session,
        ])
        .events(collect_events![PtyOutput])
}

fn export_specta_ts(
    builder: &Builder<tauri::Wry>,
    path: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    builder.export(specta_typescript::Typescript::default(), path)?;
    let contents = std::fs::read_to_string(path)?;
    if contents.contains("Channel as TAURI_CHANNEL")
        && !contents.contains("export { TAURI_CHANNEL }")
    {
        let mut updated = contents;
        if !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str("export { TAURI_CHANNEL };\n");
        std::fs::write(path, updated)?;
    }
    Ok(())
}

/// Export the TypeScript bridge exactly as the app's debug path does.
///
/// # Errors
///
/// Returns a tauri-specta export or filesystem error.
pub fn export_bindings(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let builder = specta_builder();
    export_specta_ts(&builder, path)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = specta_builder();

    #[cfg(debug_assertions)]
    export_specta_ts(&builder, "../src/bindings.ts").expect("export TypeScript bindings");

    tauri::async_runtime::spawn(ensure_daemon_running());

    let mut context = tauri::generate_context!();
    // Live E2E verification can opt into a loopback-only WebView2 CDP port via
    // an explicit numeric environment variable. Production launches leave this
    // unset so remote debugging is never enabled by default.
    if let Ok(port) = std::env::var("FCODE_E2E_CDP_PORT") {
        if let Ok(port) = port.trim().parse::<u16>() {
            if port >= 1024 {
                if let Some(window) = context.config_mut().app.windows.first_mut() {
                    let base = window
                        .additional_browser_args
                        .take()
                        .unwrap_or_else(|| {
                            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required".to_string()
                        });
                    window.additional_browser_args =
                        Some(format!("{base} --remote-debugging-port={port}"));
                }
            }
        }
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(DesktopState::default())
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            builder.mount_events(app);
            if let Some(window) = app.get_webview_window("main") {
                restore_window_bounds(&window);
                watch_window_bounds(&window);
            }
            let locale = read_restore_state()
                .get("locale")
                .and_then(Value::as_str)
                .unwrap_or("en")
                .to_string();
            tray::set_locale(&locale);
            let _ = tray::setup(app.handle());
            Ok(())
        })
        .build(context)
        .expect("build fcode desktop")
        .run(|app, event| match event {
            tauri::RunEvent::WindowEvent {
                label,
                event: WindowEvent::Destroyed,
                ..
            } => tray::on_window_destroyed(app, &label),
            tauri::RunEvent::ExitRequested { api, .. } if tray::should_prevent_exit() => {
                api.prevent_exit();
            }
            _ => {}
        });
}

fn detect_branch(cwd: &Path) -> String {
    let dot_git = cwd.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else if let Ok(text) = std::fs::read_to_string(&dot_git) {
        text.trim()
            .strip_prefix("gitdir:")
            .map(|path| cwd.join(path.trim()))
            .unwrap_or(dot_git)
    } else {
        return "not a git repo".to_string();
    };
    std::fs::read_to_string(git_dir.join("HEAD"))
        .ok()
        .and_then(|head| {
            head.trim()
                .strip_prefix("ref: refs/heads/")
                .map(str::to_string)
        })
        .unwrap_or_else(|| "detached".to_string())
}

fn data_dir() -> PathBuf {
    if let Ok(explicit) = std::env::var("FCODE_DATA_DIR") {
        if !explicit.is_empty() {
            return PathBuf::from(explicit);
        }
    }
    let app_dir = fcode_protocol::profile::profile_dir_name(
        "fcode",
        fcode_protocol::profile::active_profile(),
    );
    #[cfg(windows)]
    {
        if let Some(local_appdata) = std::env::var_os("LOCALAPPDATA") {
            if !local_appdata.is_empty() {
                return PathBuf::from(local_appdata).join(&app_dir);
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join(&app_dir);
            }
        }
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local")
        .join("share")
        .join(app_dir)
}

fn provider_config_path() -> PathBuf {
    fcode_provider::config_store::providers_path()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn daemon_keeps_a_hidden_console_for_its_children() {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        assert_ne!(DAEMON_CREATION_FLAGS & CREATE_NO_WINDOW, 0);
        assert_eq!(DAEMON_CREATION_FLAGS & DETACHED_PROCESS, 0);
    }

    #[test]
    fn stream_registry_signals_a_stop_that_arrived_after_registration() {
        let mut registry = StreamRegistry::default();
        let cancelled = registry.register("s-1").expect("registers");
        assert!(!cancelled.load(Ordering::Relaxed));
        registry.stop("s-1");
        assert!(
            cancelled.load(Ordering::Relaxed),
            "the live stream must observe the stop"
        );
        // Registering the same id again after its stop is a fresh registration:
        // the stop was consumed by the live stream, not remembered.
        registry.finish("s-1");
        assert!(registry.register("s-1").is_some());
    }

    #[test]
    fn closing_a_stream_interrupts_the_header_wait() {
        // A daemon that accepts the connection but never sends headers must
        // not keep the request alive until its timeout: the stop flag has to
        // interrupt the header wait itself.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            let held: Vec<_> = listener.incoming().filter_map(Result::ok).take(1).collect();
            // Park forever, keeping the accepted connection open so the
            // request can neither complete nor fail; only the stop flag may
            // end this test's forward call.
            std::thread::park();
            drop(held);
        });
        std::env::set_var("FCODE_DAEMON_URL", format!("http://{addr}"));
        let channel = Channel::new(|_| Ok(()));
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancelled);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let started = std::time::Instant::now();
        let outcome = runtime.block_on(async move {
            let forward = std::pin::pin!(forward_daemon_stream(
                "/api/v1/sessions/s1/stream",
                &flag,
                &channel
            ));
            tokio::pin!(forward);
            tokio::select! {
                result = &mut forward => Some(result),
                () = tokio::time::sleep(std::time::Duration::from_millis(300)) => {
                    flag.store(true, Ordering::Relaxed);
                    Some(
                        tokio::time::timeout(std::time::Duration::from_secs(5), forward)
                            .await
                            .expect("the stop flag must interrupt the header wait"),
                    )
                }
            }
        });
        std::env::remove_var("FCODE_DAEMON_URL");
        assert!(
            outcome.is_some_and(|result| result.is_ok()),
            "cancelling while waiting for response headers ended the stream cleanly"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "the header wait was interrupted, not awaited to completion"
        );
    }

    #[test]
    fn stream_registry_remembers_a_stop_that_outran_registration() {
        // The old design kept pending stops in a second mutex; a stop landing
        // between the pending check and the registration left a stream running
        // after its client was disposed. One lock must consume both orderings.
        let mut registry = StreamRegistry::default();
        registry.stop("s-2");
        assert!(
            registry.register("s-2").is_none(),
            "a stream whose id was already stopped must never start"
        );
        // The remembered stop is single-use: the next stream with the id runs.
        assert!(registry.register("s-2").is_some());
    }

    #[test]
    fn specta_bindings_export_with_daemon_patch() {
        export_bindings("../src/bindings.ts").expect("export bindings");
    }

    #[test]
    fn specta_bindings_export_includes_set_window_title() {
        let path = std::env::temp_dir().join(format!(
            "fcode-bindings-{}-set-window-title.ts",
            std::process::id()
        ));
        export_bindings(&path.display().to_string()).expect("export bindings");
        let text = std::fs::read_to_string(&path).expect("read exported bindings");
        let _ = std::fs::remove_file(&path);
        assert!(
            text.contains("setWindowTitle"),
            "bindings must expose setWindowTitle"
        );
    }

    #[test]
    fn clamp_bounds_pulls_offscreen_window_back_onto_monitor() {
        let saved = WindowBoundsState {
            width: 1440,
            height: 900,
            x: 5000,
            y: 120,
            maximized: false,
        };
        assert_eq!(
            clamp_bounds(&saved, &[(0, 0, 1920, 1080)]),
            (480, 120, 1440, 900)
        );
    }

    #[test]
    fn clamp_bounds_enforces_minimum_size_and_corner() {
        let saved = WindowBoundsState {
            width: 320,
            height: 200,
            x: -9000,
            y: -9000,
            maximized: false,
        };
        assert_eq!(
            clamp_bounds(&saved, &[(0, 0, 2560, 1440)]),
            (0, 0, 960, 640)
        );
    }

    #[test]
    fn clamp_bounds_keeps_visible_state_untouched() {
        let saved = WindowBoundsState {
            width: 1440,
            height: 900,
            x: 100,
            y: 120,
            maximized: true,
        };
        assert_eq!(
            clamp_bounds(&saved, &[(0, 0, 1920, 1080)]),
            (100, 120, 1440, 900)
        );
    }

    #[test]
    fn clamp_bounds_recovers_when_left_monitor_was_removed() {
        // Saved on a left monitor that no longer exists after a docking change.
        let saved = WindowBoundsState {
            width: 1440,
            height: 900,
            x: -1500,
            y: 0,
            maximized: false,
        };
        let monitors = [(0, 0, 1920, 1080), (1920, 0, 1280, 1024)];
        assert_eq!(clamp_bounds(&saved, &monitors), (0, 0, 1440, 900));
    }

    #[test]
    fn clamp_bounds_prefers_monitor_holding_window_center() {
        let saved = WindowBoundsState {
            width: 1280,
            height: 800,
            x: 2200,
            y: 100,
            maximized: false,
        };
        let monitors = [(0, 0, 1920, 1080), (1920, 0, 1280, 1024)];
        assert_eq!(clamp_bounds(&saved, &monitors), (1920, 100, 1280, 800));
    }

    #[test]
    fn clamp_bounds_without_monitors_falls_back_to_minimums() {
        let saved = WindowBoundsState {
            width: 100,
            height: 100,
            x: 10,
            y: 20,
            maximized: false,
        };
        assert_eq!(clamp_bounds(&saved, &[]), (10, 20, 960, 640));
    }

    #[test]
    fn window_bounds_state_roundtrips_through_json() {
        let saved = WindowBoundsState {
            width: 1440,
            height: 900,
            x: -32000,
            y: 40,
            maximized: true,
        };
        let text = serde_json::to_string(&saved).expect("serialize window bounds");
        let parsed: WindowBoundsState =
            serde_json::from_str(&text).expect("deserialize window bounds");
        assert_eq!(parsed, saved);
    }

    #[test]
    fn forward_stream_events_keeps_named_daemon_frames_and_stops_when_closed() {
        let forwarded = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&forwarded);
        let channel = Channel::new(move |body| {
            let text = match body {
                tauri::ipc::InvokeResponseBody::Json(text) => text,
                tauri::ipc::InvokeResponseBody::Raw(bytes) => {
                    String::from_utf8_lossy(&bytes).into_owned()
                }
            };
            sink.lock().expect("sink").push(text);
            Ok(())
        });
        let events = vec![
            fcode_provider::SseEvent {
                event: Some("delta".to_string()),
                id: None,
                data: "{\"text\":\"hi\"}".to_string(),
            },
            fcode_provider::SseEvent {
                event: None,
                id: None,
                data: "ignored".to_string(),
            },
            fcode_provider::SseEvent {
                event: Some("other".to_string()),
                id: None,
                data: "ignored".to_string(),
            },
            fcode_provider::SseEvent {
                event: Some("session".to_string()),
                id: Some("7".to_string()),
                data: "{\"seq\":7}".to_string(),
            },
        ];
        assert!(forward_stream_events(events, &channel));
        let captured = forwarded.lock().expect("forwarded");
        assert_eq!(captured.len(), 2);
        assert!(captured[0].contains("delta"));
        assert!(captured[0].contains("hi"));
        assert!(captured[1].contains("session"));
        assert!(captured[1].contains("seq"));
        drop(captured);

        let closed = Channel::new(|_body| {
            Err(tauri::Error::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "closed",
            )))
        });
        assert!(!forward_stream_events(
            vec![fcode_provider::SseEvent {
                event: Some("delta".to_string()),
                id: None,
                data: "{}".to_string(),
            }],
            &closed,
        ));
    }

    #[test]
    fn stream_path_validation_accepts_session_stream_only_under_api_v1() {
        assert!(validate_path("/api/v1/sessions/s1/stream").is_ok());
        assert!(validate_path("/api/v1/sessions/s1/stream?after_seq=0").is_ok());
        assert!(validate_path("/stream").is_err());
        assert!(validate_path("/api/v1/sessions/../stream").is_err());
        assert!(validate_path("/api/v1/sessions/s1/stream?x=://").is_err());
    }

    #[test]
    fn base64_encode_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
    }

    #[test]
    fn pack_clipboard_rgba_accepts_tight_and_padded_rows() {
        let tight = vec![1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(pack_clipboard_rgba(2, 1, &tight), Some(tight.clone()));
        // Two rows of 2 RGBA pixels (8 bytes) padded to a 12-byte stride.
        let padded = vec![
            1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 9, 9, 10, 11, 12, 13, 14, 15, 16, 17, 9, 9, 9, 9,
        ];
        assert_eq!(
            pack_clipboard_rgba(2, 2, &padded),
            Some(vec![1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15, 16, 17])
        );
        assert_eq!(pack_clipboard_rgba(4, 2, &tight), None);
        assert_eq!(pack_clipboard_rgba(0, 0, &[]), Some(Vec::new()));
    }
}
