// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Multi-platform system tray integration for fcode Desktop.
//!
//! Uses Tauri v2's native `tray-icon` (Windows notification area, macOS menu
//! bar, Linux StatusNotifierItem/AppIndicator) and degrades gracefully on
//! headless or Wayland sessions without a tray watcher.
//!
//! The session list is refreshed only on explicit/event-driven triggers
//! (startup, tray menu open, popover open, and daemon state transitions from
//! the frontend). There is deliberately no background timer or idle polling.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

const MENU_OPEN: &str = "tray_open";
const MENU_POPOVER: &str = "tray_popover";
const MENU_HIDE: &str = "tray_hide";
const MENU_LIGHTWEIGHT: &str = "tray_lightweight";
const MENU_TUI: &str = "tray_tui";
const MENU_QUIT: &str = "tray_quit";
const MENU_SESSIONS_EMPTY: &str = "tray_sessions_empty";
const SESSION_OPEN_PREFIX: &str = "tray_session_open:";
const SESSION_TUI_PREFIX: &str = "tray_session_tui:";

const POPOVER_LABEL: &str = "window-popover";
const POPOVER_WIDTH: f64 = 380.0;
const POPOVER_HEIGHT: f64 = 460.0;
const MAX_TRAY_SESSIONS: usize = 5;

#[cfg(any(windows, test))]
const WINDOWS_TOAST_SCRIPT: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType=WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType=WindowsRuntime] | Out-Null
$title = [System.Security.SecurityElement]::Escape($env:FCODE_NOTIFY_TITLE)
$body = [System.Security.SecurityElement]::Escape($env:FCODE_NOTIFY_BODY)
$xml = "<toast><visual><binding template='ToastText02'><text id='1'>$title</text><text id='2'>$body</text></binding></visual></toast>"
$doc = New-Object Windows.Data.Xml.Dom.XmlDocument
$doc.LoadXml($xml)
$toast = New-Object Windows.UI.Notifications.ToastNotification $doc
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($env:FCODE_NOTIFY_APP_ID).Show($toast)"#;

static TRAY_ACTIVE: AtomicBool = AtomicBool::new(false);
static LIGHTWEIGHT_MODE: AtomicBool = AtomicBool::new(true);
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);
static LOCALE_TR: AtomicBool = AtomicBool::new(false);
static SESSIONS: Mutex<Vec<TraySession>> = Mutex::new(Vec::new());
static MAIN_WINDOW_LOCK: Mutex<()> = Mutex::new(());
static PENDING_SESSION: Mutex<Option<(String, String)>> = Mutex::new(None);
static POPOVER_TOGGLE_LOCK: Mutex<()> = Mutex::new(());
static POPOVER_WINDOW_LOCK: Mutex<()> = Mutex::new(());
static SESSION_REFRESH_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayLocale {
    En,
    Tr,
}

impl TrayLocale {
    fn from_tag(tag: &str) -> Self {
        if tag.trim().eq_ignore_ascii_case("tr") {
            Self::Tr
        } else {
            Self::En
        }
    }

    fn current() -> Self {
        if LOCALE_TR.load(Ordering::SeqCst) {
            Self::Tr
        } else {
            Self::En
        }
    }
}

/// Localized tray and notification strings. Every user-visible label is
/// resolved through this table so EN/TR parity can be unit tested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrayStrings {
    menu_open: &'static str,
    menu_popover: &'static str,
    menu_hide: &'static str,
    menu_lightweight: &'static str,
    menu_tui_latest: &'static str,
    menu_quit: &'static str,
    sessions_title: &'static str,
    sessions_empty: &'static str,
    status_running: &'static str,
    status_awaiting_approval: &'static str,
    status_idle: &'static str,
    action_open_desktop: &'static str,
    action_continue_tui: &'static str,
    popover_title: &'static str,
    notification_turn_finished_title: &'static str,
    notification_turn_finished_body: &'static str,
    notification_approval_title: &'static str,
    notification_approval_body: &'static str,
    notification_session_fallback: &'static str,
}

const STRINGS_EN: TrayStrings = TrayStrings {
    menu_open: "Open fcode",
    menu_popover: "Quick panel",
    menu_hide: "Minimize to tray (Lightweight)",
    menu_lightweight: "Lightweight tray mode (unload UI when hidden)",
    menu_tui_latest: "Continue latest session in Terminal (TUI)",
    menu_quit: "Quit fcode",
    sessions_title: "Active sessions",
    sessions_empty: "No active or recent sessions",
    status_running: "● Running",
    status_awaiting_approval: "◆ Awaiting Approval",
    status_idle: "○ Idle",
    action_open_desktop: "Open in Desktop",
    action_continue_tui: "Continue in Terminal (TUI)",
    popover_title: "fcode quick panel",
    notification_turn_finished_title: "Turn finished",
    notification_turn_finished_body: "{title} finished in the background.",
    notification_approval_title: "Approval required",
    notification_approval_body: "{title} paused and is waiting for approval.",
    notification_session_fallback: "Session",
};

const STRINGS_TR: TrayStrings = TrayStrings {
    menu_open: "fcode'u Aç",
    menu_popover: "Hızlı panel",
    menu_hide: "Tepsiye küçült (Hafif)",
    menu_lightweight: "Hafif tepsi modu (gizlenince arayüzü boşalt)",
    menu_tui_latest: "Son oturumu Terminalde sürdür (TUI)",
    menu_quit: "fcode'dan Çık",
    sessions_title: "Etkin oturumlar",
    sessions_empty: "Etkin veya son oturum yok",
    status_running: "● Çalışıyor",
    status_awaiting_approval: "◆ Onay Bekliyor",
    status_idle: "○ Boşta",
    action_open_desktop: "Masaüstünde Aç",
    action_continue_tui: "Terminalde Sürdür (TUI)",
    popover_title: "fcode hızlı panel",
    notification_turn_finished_title: "Tur tamamlandı",
    notification_turn_finished_body: "{title} arka planda tamamlandı.",
    notification_approval_title: "Onay gerekli",
    notification_approval_body: "{title} duraklatıldı ve onay bekliyor.",
    notification_session_fallback: "Oturum",
};

fn tray_strings(locale: TrayLocale) -> TrayStrings {
    match locale {
        TrayLocale::En => STRINGS_EN,
        TrayLocale::Tr => STRINGS_TR,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TraySessionStatus {
    Running,
    AwaitingApproval,
    Idle,
}

impl TraySessionStatus {
    fn from_daemon(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "running" | "active" => Self::Running,
            "awaiting_approval" => Self::AwaitingApproval,
            _ => Self::Idle,
        }
    }

    fn priority(self) -> u8 {
        match self {
            Self::AwaitingApproval => 0,
            Self::Running => 1,
            Self::Idle => 2,
        }
    }

    fn label(self, strings: TrayStrings) -> &'static str {
        match self {
            Self::Running => strings.status_running,
            Self::AwaitingApproval => strings.status_awaiting_approval,
            Self::Idle => strings.status_idle,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TraySession {
    id: String,
    title: String,
    status: TraySessionStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SessionMenuAction {
    OpenDesktop(String),
    ContinueTui(String),
}

fn session_menu_action(menu_id: &str) -> Option<SessionMenuAction> {
    menu_id
        .strip_prefix(SESSION_OPEN_PREFIX)
        .map(|id| SessionMenuAction::OpenDesktop(id.to_string()))
        .or_else(|| {
            menu_id
                .strip_prefix(SESSION_TUI_PREFIX)
                .map(|id| SessionMenuAction::ContinueTui(id.to_string()))
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackgroundNotice {
    TurnFinished,
    ApprovalRequired,
}

impl BackgroundNotice {
    fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "turn_finished" => Some(Self::TurnFinished),
            "approval_required" => Some(Self::ApprovalRequired),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NotificationText {
    title: String,
    body: String,
}

fn notification_text(
    notice: BackgroundNotice,
    session_title: Option<&str>,
    locale: TrayLocale,
) -> NotificationText {
    let strings = tray_strings(locale);
    let title = session_title
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(strings.notification_session_fallback);
    let (template_title, template_body) = match notice {
        BackgroundNotice::TurnFinished => (
            strings.notification_turn_finished_title,
            strings.notification_turn_finished_body,
        ),
        BackgroundNotice::ApprovalRequired => (
            strings.notification_approval_title,
            strings.notification_approval_body,
        ),
    };
    NotificationText {
        title: template_title.to_string(),
        body: template_body.replace("{title}", title),
    }
}

fn should_prevent_exit_for(tray_active: bool, quit_requested: bool, lightweight: bool) -> bool {
    tray_active && lightweight && !quit_requested
}

/// Returns `true` when closing the last WebView window should keep the Rust
/// tray process running instead of exiting the application.
pub fn should_prevent_exit() -> bool {
    should_prevent_exit_for(
        TRAY_ACTIVE.load(Ordering::SeqCst),
        QUIT_REQUESTED.load(Ordering::SeqCst),
        LIGHTWEIGHT_MODE.load(Ordering::SeqCst),
    )
}

/// Update the language used by tray menus, tooltips, and notifications.
pub fn set_locale(locale: &str) {
    let is_tr = matches!(TrayLocale::from_tag(locale), TrayLocale::Tr);
    LOCALE_TR.store(is_tr, Ordering::SeqCst);
}

fn target_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    app.get_webview_window("main").or_else(|| {
        app.webview_windows()
            .into_iter()
            .find(|(label, _)| label != POPOVER_LABEL)
            .map(|(_, window)| window)
    })
}

fn focus_existing_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    window
        .unminimize()
        .map_err(|error| format!("cannot restore desktop window: {error}"))?;
    window
        .show()
        .map_err(|error| format!("cannot show desktop window: {error}"))?;
    window
        .set_focus()
        .map_err(|error| format!("cannot focus desktop window: {error}"))?;
    Ok(())
}

/// Run a window or network task on Tauri's blocking thread pool so the main
/// thread and tray event loop stay free.
async fn run_off_main_thread<F, T>(task: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| format!("fcode-desktop background task failed: {error}"))?
}

fn spawn_tray_task<F>(task: F)
where
    F: FnOnce() -> Result<(), String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = task() {
            eprintln!("fcode-desktop: tray task failed: {error}");
        }
    });
}

fn restore_main_window_blocking(app: &AppHandle) -> Result<(), String> {
    let _guard = MAIN_WINDOW_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(window) = target_window(app) {
        return focus_existing_window(&window);
    }
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("fcode")
        .inner_size(1280.0, 820.0)
        .min_inner_size(960.0, 640.0)
        .build()
        .map_err(|error| format!("cannot create desktop window: {error}"))?;
    Ok(())
}

fn encode_query_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn hide_main_window(app: &AppHandle) {
    if let Some(window) = target_window(app) {
        if TRAY_ACTIVE.load(Ordering::SeqCst) && LIGHTWEIGHT_MODE.load(Ordering::SeqCst) {
            // Destroy the WebView surface in Lightweight Mode so WebView2 RAM
            // and GPU drop to zero while the tray and daemon remain alive.
            let _ = window.close();
        } else {
            let _ = window.hide();
        }
    }
}

fn parse_sessions(body: &str) -> Vec<TraySession> {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(entries) = parsed.get("sessions").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut sessions: Vec<TraySession> = entries
        .iter()
        .filter_map(|entry| {
            let id = entry
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|id| !id.is_empty())?
                .to_string();
            let title = entry
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or(&id)
                .to_string();
            let status = entry
                .get("status")
                .and_then(|v| v.as_str())
                .map(TraySessionStatus::from_daemon)
                .unwrap_or(TraySessionStatus::Idle);
            Some(TraySession { id, title, status })
        })
        .collect();
    // Stable sort keeps daemon recency order inside each status bucket.
    sessions.sort_by_key(|session| session.status.priority());
    sessions.truncate(MAX_TRAY_SESSIONS);
    sessions
}

fn parse_latest_session_id(body: &str) -> Option<String> {
    parse_sessions(body).into_iter().next().map(|session| session.id)
}

fn build_tui_args_with_resume(mut base_args: Vec<String>, session_id: Option<&str>) -> Vec<String> {
    if let Some(id) = session_id.map(str::trim).filter(|id| !id.is_empty()) {
        base_args.push("--resume".to_string());
        base_args.push(id.to_string());
    }
    base_args
}

fn fetch_daemon_body(path: &str) -> Option<String> {
    let base = crate::daemon_url();
    let url = reqwest::Url::parse(&base).ok()?;
    let host = url.host_str()?.trim_matches(['[', ']']).to_string();
    let port = url.port_or_known_default()?;
    let timeout = Duration::from_millis(800);
    let mut stream = (host.as_str(), port)
        .to_socket_addrs()
        .ok()?
        .find_map(|addr| TcpStream::connect_timeout(&addr, timeout).ok())?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let host_header = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let request = format!(
        "GET {path} HTTP/1.0\r\nHost: {host_header}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut buf = Vec::new();
    stream.take(256 * 1024).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let (_, body) = text.split_once("\r\n\r\n")?;
    Some(body.to_string())
}

fn fetch_latest_session_id() -> Option<String> {
    fetch_daemon_body("/api/v1/sessions")
        .and_then(|body| parse_latest_session_id(&body))
}

fn fetch_tray_sessions() -> Vec<TraySession> {
    fetch_daemon_body("/api/v1/sessions")
        .map(|body| parse_sessions(&body))
        .unwrap_or_default()
}

fn resolve_tui_command() -> (std::path::PathBuf, Vec<String>) {
    let binary = if cfg!(windows) {
        "fcode-tui.exe"
    } else {
        "fcode-tui"
    };
    let candidate = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(binary)))
        .filter(|path| path.is_file());
    match candidate {
        Some(path) => (path, Vec::new()),
        None => (std::path::PathBuf::from("fcode"), vec!["tui".to_string()]),
    }
}

#[cfg(unix)]
fn reap_child(mut child: std::process::Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

#[cfg(all(unix, not(target_os = "macos")))]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn terminal_args_for(bin: &str, cmdline: &str) -> Vec<String> {
    let base = std::path::Path::new(bin)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(bin);
    let prefix: &[&str] = match base {
        "kitty" => &["sh", "-lc"],
        "wezterm" => &["start", "--", "sh", "-lc"],
        "gnome-terminal" => &["--", "sh", "-lc"],
        _ => &["-e", "sh", "-lc"],
    };
    let mut argv: Vec<String> = prefix.iter().map(|s| (*s).to_string()).collect();
    argv.push(cmdline.to_string());
    argv
}

fn launch_tui_for(session_id: Option<&str>) -> Result<(), String> {
    let (program, base_args) = resolve_tui_command();
    let target = match session_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => Some(id.to_string()),
        None => fetch_latest_session_id(),
    };
    let args = build_tui_args_with_resume(base_args, target.as_deref());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        let mut wt = std::process::Command::new("wt.exe");
        wt.arg(&program).args(&args);
        if wt.spawn().is_ok() {
            return Ok(());
        }
        let mut cmd = std::process::Command::new(&program);
        cmd.args(&args).creation_flags(CREATE_NEW_CONSOLE);
        match cmd.spawn() {
            Ok(_) => Ok(()),
            Err(error) => {
                eprintln!("fcode-desktop: failed to launch TUI in terminal: {error}");
                Err(format!("failed to launch TUI in terminal: {error}"))
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        let mut parts = vec![program.display().to_string()];
        parts.extend(args);
        let joined = parts
            .into_iter()
            .map(|p| format!("'{}'", p.replace('\'', "'\\''")))
            .collect::<Vec<_>>()
            .join(" ");
        let escaped = joined.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("tell application \"Terminal\" to do script \"{escaped}\"");
        match std::process::Command::new("osascript")
            .args(["-e", &script])
            .spawn()
        {
            Ok(child) => {
                reap_child(child);
                Ok(())
            }
            Err(error) => {
                eprintln!("fcode-desktop: failed to launch Terminal for TUI: {error}");
                Err(format!("failed to launch Terminal for TUI: {error}"))
            }
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut cmd_parts = vec![shell_quote(&program.display().to_string())];
        cmd_parts.extend(args.iter().map(|a| shell_quote(a)));
        let cmdline = cmd_parts.join(" ");
        let mut candidates: Vec<String> = Vec::new();
        if let Ok(term) = std::env::var("TERMINAL") {
            if !term.trim().is_empty() {
                candidates.push(term.trim().to_string());
            }
        }
        for bin in [
            "x-terminal-emulator",
            "kitty",
            "wezterm",
            "alacritty",
            "gnome-terminal",
            "konsole",
            "xterm",
        ] {
            candidates.push(bin.to_string());
        }
        for bin in candidates {
            let argv = terminal_args_for(&bin, &cmdline);
            if let Ok(child) = std::process::Command::new(&bin).args(&argv).spawn() {
                reap_child(child);
                return Ok(());
            }
        }
        eprintln!("fcode-desktop: no terminal emulator found to launch TUI");
        Err("no terminal emulator found to launch TUI".to_string())
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = (&program, &args);
        Err("launching the TUI is not supported on this platform".to_string())
    }
}

fn truncate_label(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}…", truncated.trim_end())
    } else {
        truncated
    }
}

fn session_menu_label(session: &TraySession, strings: TrayStrings) -> String {
    format!(
        "{} · {}",
        session.status.label(strings),
        truncate_label(&session.title, 48)
    )
}

fn build_tray_menu(
    app: &AppHandle,
    sessions: &[TraySession],
) -> Result<Menu<tauri::Wry>, Box<dyn std::error::Error>> {
    let strings = tray_strings(TrayLocale::current());
    let menu = Menu::new(app)?;
    let open = MenuItem::with_id(app, MENU_OPEN, strings.menu_open, true, None::<&str>)?;
    let popover = MenuItem::with_id(app, MENU_POPOVER, strings.menu_popover, true, None::<&str>)?;
    let hide = MenuItem::with_id(app, MENU_HIDE, strings.menu_hide, true, None::<&str>)?;
    let lightweight = CheckMenuItem::with_id(
        app,
        MENU_LIGHTWEIGHT,
        strings.menu_lightweight,
        true,
        LIGHTWEIGHT_MODE.load(Ordering::SeqCst),
        None::<&str>,
    )?;
    let tui = MenuItem::with_id(app, MENU_TUI, strings.menu_tui_latest, true, None::<&str>)?;
    let sep_sessions = PredefinedMenuItem::separator(app)?;
    let sessions_menu = Submenu::new(app, strings.sessions_title, true)?;
    if sessions.is_empty() {
        let empty = MenuItem::with_id(
            app,
            MENU_SESSIONS_EMPTY,
            strings.sessions_empty,
            false,
            None::<&str>,
        )?;
        sessions_menu.append(&empty)?;
    } else {
        for session in sessions {
            let session_sub =
                Submenu::new(app, session_menu_label(session, strings), true)?;
            let open_desktop = MenuItem::with_id(
                app,
                format!("{SESSION_OPEN_PREFIX}{}", session.id),
                strings.action_open_desktop,
                true,
                None::<&str>,
            )?;
            let continue_tui = MenuItem::with_id(
                app,
                format!("{SESSION_TUI_PREFIX}{}", session.id),
                strings.action_continue_tui,
                true,
                None::<&str>,
            )?;
            session_sub.append(&open_desktop)?;
            session_sub.append(&continue_tui)?;
            sessions_menu.append(&session_sub)?;
        }
    }
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, strings.menu_quit, true, None::<&str>)?;

    menu.append(&open)?;
    menu.append(&popover)?;
    menu.append(&hide)?;
    menu.append(&lightweight)?;
    menu.append(&tui)?;
    menu.append(&sep_sessions)?;
    menu.append(&sessions_menu)?;
    menu.append(&sep)?;
    menu.append(&quit)?;
    Ok(menu)
}

fn cache_sessions(sessions: Vec<TraySession>) -> Vec<TraySession> {
    let mut guard = SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = sessions.clone();
    sessions
}

fn rebuild_menu_from_cache(app: &AppHandle) {
    let sessions = SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let Ok(menu) = build_tray_menu(app, &sessions) else {
        return;
    };
    if let Some(tray) = app.tray_by_id("fcode-tray") {
        let _ = tray.set_menu(Some(menu));
    }
}

/// Fetch the current session list and rebuild the tray menu. Blocks on the
/// daemon socket, so callers on the UI or tray event thread must use the
/// off-thread helpers below.
pub fn refresh_sessions(app: &AppHandle) {
    if !TRAY_ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    let _guard = SESSION_REFRESH_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let sessions = cache_sessions(fetch_tray_sessions());
    let Ok(menu) = build_tray_menu(app, &sessions) else {
        return;
    };
    if let Some(tray) = app.tray_by_id("fcode-tray") {
        let _ = tray.set_menu(Some(menu));
    }
}

/// Queue an event-driven tray refresh without blocking the caller.
pub fn refresh_sessions_in_background(app: &AppHandle) {
    let app = app.clone();
    spawn_tray_task(move || {
        refresh_sessions(&app);
        Ok(())
    });
}

/// Refresh the tray menu off the main thread and report completion to async commands.
pub async fn refresh_sessions_off_thread(app: &AppHandle) -> Result<(), String> {
    let app = app.clone();
    run_off_main_thread(move || {
        refresh_sessions(&app);
        Ok(())
    })
    .await
}

fn popover_position(
    monitor_origin: (i32, i32),
    monitor_size: (u32, u32),
    scale: f64,
) -> (i32, i32) {
    const MARGIN: i32 = 16;
    let width = (POPOVER_WIDTH * scale).round() as i32;
    let height = (POPOVER_HEIGHT * scale).round() as i32;
    let margin = (f64::from(MARGIN) * scale).round() as i32;
    let max_x = (monitor_size.0 as i32).saturating_sub(width + margin).max(0);
    let max_y = (monitor_size.1 as i32).saturating_sub(height + margin).max(0);
    (
        monitor_origin.0.saturating_add(max_x),
        monitor_origin.1.saturating_add(max_y),
    )
}

fn position_popover_window(window: &tauri::WebviewWindow) {
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let origin = monitor.position();
        let size = monitor.size();
        let (x, y) = popover_position(
            (origin.x, origin.y),
            (size.width, size.height),
            monitor.scale_factor(),
        );
        let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
    }
}

fn ensure_popover_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    let _guard = POPOVER_WINDOW_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(window) = app.get_webview_window(POPOVER_LABEL) {
        return Some(window);
    }
    let title = tray_strings(TrayLocale::current()).popover_title;
    let window = WebviewWindowBuilder::new(
        app,
        POPOVER_LABEL,
        WebviewUrl::App("index.html?popover=1".into()),
    )
    .title(title)
    .inner_size(POPOVER_WIDTH, POPOVER_HEIGHT)
    .resizable(false)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .build()
    .ok()?;
    let hide_on_event = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let _ = hide_on_event.hide();
        }
        WindowEvent::Focused(false) => {
            let _ = hide_on_event.hide();
        }
        _ => {}
    });
    Some(window)
}

fn toggle_popover(app: &AppHandle) {
    let app = app.clone();
    spawn_tray_task(move || toggle_popover_blocking(&app));
}

fn toggle_popover_blocking(app: &AppHandle) -> Result<(), String> {
    let _guard = POPOVER_TOGGLE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(window) = ensure_popover_window(app) else {
        return restore_main_window_blocking(app);
    };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
        return Ok(());
    }
    position_popover_window(&window);
    let _ = window.show();
    let _ = window.set_focus();
    let _ = app.emit("tray-popover-refresh", ());
    refresh_sessions(app);
    Ok(())
}

/// Remember a session the user asked to open, together with the window the
/// request targets, so a still-loading target window can pick it up at boot
/// while no other window consumes a request meant for its peer.
fn remember_pending_session(window_label: &str, session_id: &str) {
    let mut guard = PENDING_SESSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some((window_label.to_string(), session_id.to_string()));
}

/// Return and clear the requested session when it targets this window.
pub fn take_pending_session(for_label: &str) -> Option<String> {
    let mut guard = PENDING_SESSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match guard.as_ref() {
        Some((label, _)) if label == for_label => guard.take().map(|(_, session)| session),
        _ => None,
    }
}

/// Clear the remembered session once the live target window acknowledged it.
pub fn ack_pending_session(label: &str, expected: &str) {
    let mut guard = PENDING_SESSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.as_ref().is_some_and(|(l, s)| l == label && s == expected) {
        *guard = None;
    }
}

/// Focus the desktop window on a specific session, or open a new main window
/// routed to that session when Lightweight Mode destroyed the surface.
pub async fn open_session_in_desktop(app: &AppHandle, session_id: &str) -> Result<(), String> {
    let app = app.clone();
    let session_id = session_id.to_string();
    run_off_main_thread(move || open_session_in_desktop_blocking(&app, &session_id)).await
}

fn open_session_in_desktop_blocking(app: &AppHandle, session_id: &str) -> Result<(), String> {
    let id = session_id.trim();
    if let Some(popover) = app.get_webview_window(POPOVER_LABEL) {
        let _ = popover.hide();
    }
    if id.is_empty() {
        return restore_main_window_blocking(app);
    }
    let _guard = MAIN_WINDOW_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(window) = target_window(app) {
        focus_existing_window(&window)?;
        remember_pending_session(window.label(), id);
        window
            .emit_to(window.label(), "tray-open-session", id.to_string())
            .map_err(|error| format!("cannot deliver session open event: {error}"))?;
        return Ok(());
    }
    let url = format!("index.html?session={}", encode_query_component(id));
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App(url.into()))
        .title("fcode")
        .inner_size(1280.0, 820.0)
        .min_inner_size(960.0, 640.0)
        .build()
        .map_err(|error| format!("cannot create desktop window: {error}"))?;
    Ok(())
}

/// Launch the TUI terminal attached to a specific session.
pub fn continue_session_in_tui(session_id: &str) -> Result<(), String> {
    launch_tui_for(Some(session_id))
}

fn is_main_hidden(app: &AppHandle) -> bool {
    match app.get_webview_window("main") {
        Some(window) => {
            !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(false)
        }
        None => true,
    }
}

#[cfg(unix)]
fn spawn_notification_command(mut command: std::process::Command) -> Result<(), String> {
    use std::process::Stdio;
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let child = command
        .spawn()
        .map_err(|error| format!("cannot start notification command: {error}"))?;
    reap_child(child);
    Ok(())
}

fn notification_app_id(identifier: &str) -> String {
    let trimmed = identifier.trim();
    if trimmed.is_empty() {
        "fcode".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn send_native_notification(_app_id: &str, title: &str, body: &str) -> Result<(), String> {
    let mut command = std::process::Command::new("notify-send");
    command.args(["--app-name=fcode", "--", title, body]);
    spawn_notification_command(command)
}

#[cfg(target_os = "macos")]
fn send_native_notification(_app_id: &str, title: &str, body: &str) -> Result<(), String> {
    let escaped = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        escaped(body),
        escaped(title)
    );
    let mut command = std::process::Command::new("osascript");
    command.args(["-e", &script]);
    spawn_notification_command(command)
}

#[cfg(windows)]
fn send_native_notification(app_id: &str, title: &str, body: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            WINDOWS_TOAST_SCRIPT,
        ])
        .env("FCODE_NOTIFY_APP_ID", app_id)
        .env("FCODE_NOTIFY_TITLE", title)
        .env("FCODE_NOTIFY_BODY", body)
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("cannot start notification command: {error}"))
}

#[cfg(not(any(unix, windows)))]
fn send_native_notification(_app_id: &str, _title: &str, _body: &str) -> Result<(), String> {
    Ok(())
}

/// Send a native OS notification when a background turn finishes or pauses on
/// approval while the main window is hidden or unloaded. Returns whether a
/// notification was actually emitted.
pub fn notify_background(
    app: &AppHandle,
    kind: &str,
    session_id: Option<&str>,
    session_title: Option<&str>,
) -> Result<bool, String> {
    if !is_main_hidden(app) {
        return Ok(false);
    }
    let Some(notice) = BackgroundNotice::parse(kind) else {
        return Ok(false);
    };
    let cached_title = session_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .and_then(|id| {
            SESSIONS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .find(|session| session.id == id)
                .map(|session| session.title.clone())
        });
    let title = session_title
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .or(cached_title);
    let text = notification_text(notice, title.as_deref(), TrayLocale::current());
    let app_id = notification_app_id(&app.config().identifier);
    send_native_notification(&app_id, &text.title, &text.body)?;
    Ok(true)
}

/// Tell an already-created quick-panel window about a locale change.
pub fn notify_locale_changed(app: &AppHandle, locale: &str) {
    let _ = app.emit_to(POPOVER_LABEL, "tray-locale-changed", locale.to_string());
}

/// Install the system tray icon and context menu. Returns `Ok(())` even when
/// the host environment does not provide a tray watcher so startup never fails.
pub fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let sessions = SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let menu = build_tray_menu(app, &sessions)?;

    let mut builder = TrayIconBuilder::with_id("fcode-tray")
        .menu(&menu)
        .tooltip("fcode")
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            MENU_OPEN => {
                let app = app.clone();
                spawn_tray_task(move || restore_main_window_blocking(&app));
            }
            MENU_POPOVER => toggle_popover(app),
            MENU_HIDE => hide_main_window(app),
            MENU_LIGHTWEIGHT => {
                let next = !LIGHTWEIGHT_MODE.load(Ordering::SeqCst);
                LIGHTWEIGHT_MODE.store(next, Ordering::SeqCst);
                rebuild_menu_from_cache(app);
            }
            MENU_TUI => {
                spawn_tray_task(move || launch_tui_for(None));
            }
            MENU_QUIT => {
                QUIT_REQUESTED.store(true, Ordering::SeqCst);
                app.exit(0);
            }
            other => match session_menu_action(other) {
                Some(SessionMenuAction::OpenDesktop(id)) => {
                    let app = app.clone();
                    spawn_tray_task(move || open_session_in_desktop_blocking(&app, &id));
                }
                Some(SessionMenuAction::ContinueTui(id)) => {
                    spawn_tray_task(move || continue_session_in_tui(&id));
                }
                None => {}
            },
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => toggle_popover(tray.app_handle()),
            TrayIconEvent::Click {
                button: MouseButton::Right,
                button_state: MouseButtonState::Down,
                ..
            } => refresh_sessions_in_background(tray.app_handle()),
            _ => {}
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    #[cfg(target_os = "linux")]
    if !linux_tray_library_available() {
        eprintln!("fcode-desktop: system tray skipped (appindicator library unavailable)");
        return Ok(());
    }

    match builder.build(app) {
        Ok(_) => {
            TRAY_ACTIVE.store(true, Ordering::SeqCst);
            refresh_sessions_in_background(app);
        }
        Err(error) => {
            TRAY_ACTIVE.store(false, Ordering::SeqCst);
            eprintln!("fcode-desktop: system tray unavailable: {error}");
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn linux_tray_library_available() -> bool {
    const LIB_NAMES: [&str; 2] = ["libayatana-appindicator3.so.1", "libappindicator3.so.1"];
    const SEARCH_DIRS: [&str; 6] = [
        "/usr/lib",
        "/usr/lib64",
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/lib/x86_64-linux-gnu",
        "/lib/aarch64-linux-gnu",
    ];
    for dir in SEARCH_DIRS {
        for name in LIB_NAMES {
            if std::path::Path::new(dir).join(name).exists() {
                return true;
            }
        }
    }
    if let Ok(output) = std::process::Command::new("ldconfig").arg("-p").output() {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            if LIB_NAMES.iter().any(|name| text.contains(name)) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_prevent_exit_only_when_tray_active_lightweight_and_not_quitting() {
        assert!(should_prevent_exit_for(true, false, true));
        assert!(!should_prevent_exit_for(false, false, true));
        assert!(!should_prevent_exit_for(true, true, true));
        assert!(!should_prevent_exit_for(true, false, false));
    }

    #[test]
    fn parse_latest_session_id_prefers_active_then_first() {
        let body = r#"{"sessions":[{"id":"idle-1","status":"idle"},{"id":"run-2","status":"running"}]}"#;
        assert_eq!(parse_latest_session_id(body).as_deref(), Some("run-2"));
        let only_idle = r#"{"sessions":[{"id":"idle-1","status":"idle"}]}"#;
        assert_eq!(parse_latest_session_id(only_idle).as_deref(), Some("idle-1"));
        assert_eq!(parse_latest_session_id(r#"{"sessions":[]}"#), None);
        assert_eq!(parse_latest_session_id("not json"), None);
    }

    #[test]
    fn parse_sessions_limits_to_five_and_orders_active_before_idle() {
        let body = r#"{"sessions":[
            {"id":"idle-1","title":"One","status":"idle"},
            {"id":"idle-2","title":"Two","status":"idle"},
            {"id":"idle-3","title":"Three","status":"idle"},
            {"id":"idle-4","title":"Four","status":"idle"},
            {"id":"idle-5","title":"Five","status":"idle"},
            {"id":"run-6","title":"Running","status":"active"},
            {"id":"ask-7","title":"Approval","status":"awaiting_approval"},
            {"id":"bad","title":"No Status"}
        ]}"#;
        let sessions = parse_sessions(body);
        assert_eq!(sessions.len(), 5);
        assert_eq!(sessions[0].id, "ask-7");
        assert_eq!(sessions[0].status, TraySessionStatus::AwaitingApproval);
        assert_eq!(sessions[1].id, "run-6");
        assert_eq!(sessions[1].status, TraySessionStatus::Running);
        assert!(sessions[2..]
            .iter()
            .all(|session| session.status == TraySessionStatus::Idle));
    }

    #[test]
    fn status_labels_include_indicators_in_both_locales() {
        let en = tray_strings(TrayLocale::En);
        let tr = tray_strings(TrayLocale::Tr);
        assert!(en.status_running.starts_with('●'));
        assert!(en.status_awaiting_approval.starts_with('◆'));
        assert!(en.status_idle.starts_with('○'));
        assert!(tr.status_running.starts_with('●'));
        assert!(tr.status_awaiting_approval.starts_with('◆'));
        assert!(tr.status_idle.starts_with('○'));
        assert_ne!(en.menu_open, tr.menu_open);
        assert_ne!(en.action_open_desktop, tr.action_open_desktop);
        assert_ne!(en.action_continue_tui, tr.action_continue_tui);
        assert_ne!(
            en.notification_turn_finished_title,
            tr.notification_turn_finished_title
        );
    }

    #[test]
    fn tray_localization_matches_json_dictionary_keys_and_placeholders() {
        let en: serde_json::Value =
            serde_json::from_str(include_str!("../../src/i18n/en.json")).expect("en json");
        let tr: serde_json::Value =
            serde_json::from_str(include_str!("../../src/i18n/tr.json")).expect("tr json");
        let keys = [
            ("tray.menu.open", STRINGS_EN.menu_open, STRINGS_TR.menu_open),
            (
                "tray.menu.popover",
                STRINGS_EN.menu_popover,
                STRINGS_TR.menu_popover,
            ),
            ("tray.menu.hide", STRINGS_EN.menu_hide, STRINGS_TR.menu_hide),
            (
                "tray.menu.lightweight",
                STRINGS_EN.menu_lightweight,
                STRINGS_TR.menu_lightweight,
            ),
            (
                "tray.menu.tuiLatest",
                STRINGS_EN.menu_tui_latest,
                STRINGS_TR.menu_tui_latest,
            ),
            ("tray.menu.quit", STRINGS_EN.menu_quit, STRINGS_TR.menu_quit),
            (
                "tray.sessions.title",
                STRINGS_EN.sessions_title,
                STRINGS_TR.sessions_title,
            ),
            (
                "tray.sessions.empty",
                STRINGS_EN.sessions_empty,
                STRINGS_TR.sessions_empty,
            ),
            (
                "tray.status.running",
                STRINGS_EN.status_running,
                STRINGS_TR.status_running,
            ),
            (
                "tray.status.awaitingApproval",
                STRINGS_EN.status_awaiting_approval,
                STRINGS_TR.status_awaiting_approval,
            ),
            (
                "tray.status.idle",
                STRINGS_EN.status_idle,
                STRINGS_TR.status_idle,
            ),
            (
                "tray.action.openDesktop",
                STRINGS_EN.action_open_desktop,
                STRINGS_TR.action_open_desktop,
            ),
            (
                "tray.action.continueTui",
                STRINGS_EN.action_continue_tui,
                STRINGS_TR.action_continue_tui,
            ),
            (
                "tray.popover.title",
                STRINGS_EN.popover_title,
                STRINGS_TR.popover_title,
            ),
        ];
        for (key, en_value, tr_value) in keys {
            assert_eq!(en.get(key).and_then(|v| v.as_str()), Some(en_value), "{key}");
            assert_eq!(tr.get(key).and_then(|v| v.as_str()), Some(tr_value), "{key}");
        }
        assert_eq!(
            en.get("tray.notification.turnFinished.title")
                .and_then(|v| v.as_str()),
            Some(STRINGS_EN.notification_turn_finished_title)
        );
        assert_eq!(
            en.get("tray.notification.turnFinished.body")
                .and_then(|v| v.as_str()),
            Some(STRINGS_EN.notification_turn_finished_body)
        );
        assert_eq!(
            en.get("tray.notification.approval.title")
                .and_then(|v| v.as_str()),
            Some(STRINGS_EN.notification_approval_title)
        );
        assert_eq!(
            en.get("tray.notification.approval.body")
                .and_then(|v| v.as_str()),
            Some(STRINGS_EN.notification_approval_body)
        );
        assert_eq!(
            tr.get("tray.notification.turnFinished.title")
                .and_then(|v| v.as_str()),
            Some(STRINGS_TR.notification_turn_finished_title)
        );
        assert_eq!(
            tr.get("tray.notification.turnFinished.body")
                .and_then(|v| v.as_str()),
            Some(STRINGS_TR.notification_turn_finished_body)
        );
        assert_eq!(
            tr.get("tray.notification.approval.title")
                .and_then(|v| v.as_str()),
            Some(STRINGS_TR.notification_approval_title)
        );
        assert_eq!(
            tr.get("tray.notification.approval.body")
                .and_then(|v| v.as_str()),
            Some(STRINGS_TR.notification_approval_body)
        );
    }

    #[test]
    fn notification_text_interpolates_title_for_finish_and_approval() {
        let finished = notification_text(
            BackgroundNotice::TurnFinished,
            Some("Fix tray"),
            TrayLocale::En,
        );
        assert_eq!(finished.title, "Turn finished");
        assert!(finished.body.contains("Fix tray"));
        let approval = notification_text(
            BackgroundNotice::ApprovalRequired,
            None,
            TrayLocale::Tr,
        );
        assert_eq!(approval.title, "Onay gerekli");
        assert!(approval.body.contains("Oturum"));
        assert_eq!(
            BackgroundNotice::parse("approval_required"),
            Some(BackgroundNotice::ApprovalRequired)
        );
        assert_eq!(BackgroundNotice::parse("unknown"), None);
    }

    #[test]
    fn build_tui_args_appends_resume_only_when_present() {
        assert_eq!(
            build_tui_args_with_resume(vec!["tui".to_string()], Some("sess-42")),
            vec!["tui", "--resume", "sess-42"]
        );
        assert_eq!(
            build_tui_args_with_resume(vec![], Some("   ")),
            Vec::<String>::new()
        );
        assert_eq!(
            build_tui_args_with_resume(vec!["tui".to_string()], None),
            vec!["tui"]
        );
    }

    #[test]
    fn popover_position_clamps_inside_small_and_offset_monitors() {
        assert_eq!(popover_position((0, 0), (1920, 1080), 1.0), (1524, 604));
        assert_eq!(popover_position((1920, 0), (1280, 800), 1.0), (2804, 324));
        assert_eq!(popover_position((0, 0), (320, 240), 1.0), (0, 0));
    }

    #[test]
    fn popover_position_scales_to_physical_pixels() {
        assert_eq!(popover_position((0, 0), (1920, 1080), 1.25), (1425, 485));
        assert_eq!(popover_position((0, 0), (1920, 1080), 1.5), (1326, 366));
        assert_eq!(popover_position((1920, 0), (1280, 800), 2.0), (2408, 0));
    }

    #[test]
    fn encode_query_component_escapes_unsafe_session_ids() {
        assert_eq!(encode_query_component("ses-42_a.b"), "ses-42_a.b");
        assert_eq!(encode_query_component("a b/c?d"), "a%20b%2Fc%3Fd");
    }

    #[test]
    fn session_menu_label_localizes_and_truncates_long_titles() {
        let session = TraySession {
            id: "ses-1".to_string(),
            title: "x".repeat(80),
            status: TraySessionStatus::Running,
        };
        let label = session_menu_label(&session, STRINGS_TR);
        assert!(label.starts_with("● Çalışıyor · "));
        assert!(label.ends_with('…'));
        assert!(label.chars().count() < 70);
    }

    #[test]
    fn session_menu_action_maps_open_id_to_desktop_and_tui_id_to_terminal() {
        assert_eq!(
            session_menu_action(&format!("{SESSION_OPEN_PREFIX}ses-1")),
            Some(SessionMenuAction::OpenDesktop("ses-1".to_string()))
        );
        assert_eq!(
            session_menu_action(&format!("{SESSION_TUI_PREFIX}ses-2")),
            Some(SessionMenuAction::ContinueTui("ses-2".to_string()))
        );
        assert_eq!(session_menu_action("tray_open"), None);
    }

    #[test]
    fn notification_app_id_matches_installed_application_identifier() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri config json");
        let identifier = config["identifier"].as_str().expect("config identifier");
        assert_eq!(identifier, "dev.fcode.desktop");
        assert_eq!(notification_app_id(identifier), identifier);
        assert_eq!(notification_app_id("  dev.fcode.desktop  "), identifier);
        assert_eq!(notification_app_id("   "), "fcode");
    }

    #[test]
    fn windows_toast_script_uses_configured_app_user_model_id() {
        assert!(WINDOWS_TOAST_SCRIPT.contains("CreateToastNotifier($env:FCODE_NOTIFY_APP_ID)"));
        assert!(!WINDOWS_TOAST_SCRIPT.contains("CreateToastNotifier('fcode')"));
    }

    #[test]
    #[cfg(unix)]
    fn spawn_notification_command_reports_missing_program() {
        let missing = std::process::Command::new("fcode-missing-notifier-program");
        assert!(spawn_notification_command(missing).is_err());
        let ok = std::process::Command::new("true");
        assert!(spawn_notification_command(ok).is_ok());
    }

    #[test]
    fn pending_session_round_trips_within_its_target_window_only() {
        remember_pending_session("main", "ses-1");
        assert_eq!(take_pending_session("window-2"), None);
        ack_pending_session("window-2", "ses-1");
        assert_eq!(take_pending_session("main").as_deref(), Some("ses-1"));
        remember_pending_session("main", "ses-2");
        ack_pending_session("main", "ses-9");
        assert_eq!(take_pending_session("main").as_deref(), Some("ses-2"));
        remember_pending_session("window-3", "ses-3");
        ack_pending_session("window-3", "ses-3");
        assert_eq!(take_pending_session("window-3"), None);
    }

    #[test]
    fn run_off_main_thread_executes_off_caller_thread_and_propagates_result() {
        let caller = std::thread::current().id();
        let child = tauri::async_runtime::block_on(run_off_main_thread(move || {
            Ok(std::thread::current().id())
        }))
        .expect("task result");
        assert_ne!(caller, child);
        let error =
            tauri::async_runtime::block_on(run_off_main_thread(move || -> Result<(), String> {
                Err("window creation failed".to_string())
            }))
            .expect_err("task error");
        assert_eq!(error, "window creation failed");
    }
}
