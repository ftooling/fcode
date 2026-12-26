// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Multi-platform system tray integration for fcode Desktop.
//!
//! Uses Tauri v2's native `tray-icon` (Windows notification area, macOS menu
//! bar, Linux StatusNotifierItem/AppIndicator) and degrades gracefully on
//! headless or Wayland sessions without a tray watcher.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

const MENU_OPEN: &str = "tray_open";
const MENU_HIDE: &str = "tray_hide";
const MENU_LIGHTWEIGHT: &str = "tray_lightweight";
const MENU_TUI: &str = "tray_tui";
const MENU_QUIT: &str = "tray_quit";

static TRAY_ACTIVE: AtomicBool = AtomicBool::new(false);
static LIGHTWEIGHT_MODE: AtomicBool = AtomicBool::new(true);
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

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

fn target_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    app.get_webview_window("main")
        .or_else(|| app.webview_windows().into_values().next())
}

fn restore_main_window(app: &AppHandle) {
    if let Some(window) = target_window(app) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("fcode")
        .inner_size(1280.0, 820.0)
        .min_inner_size(960.0, 640.0)
        .build();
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

fn parse_latest_session_id(body: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(body).ok()?;
    let sessions = parsed.get("sessions")?.as_array()?;
    sessions
        .iter()
        .find_map(|entry| {
            let status = entry.get("status").and_then(|v| v.as_str()).unwrap_or("");
            if status == "running" || status == "awaiting_approval" {
                entry
                    .get("id")
                    .and_then(|v| v.as_str())
                    .filter(|id| !id.trim().is_empty())
                    .map(ToString::to_string)
            } else {
                None
            }
        })
        .or_else(|| {
            sessions.first().and_then(|entry| {
                entry
                    .get("id")
                    .and_then(|v| v.as_str())
                    .filter(|id| !id.trim().is_empty())
                    .map(ToString::to_string)
            })
        })
}

fn build_tui_args_with_resume(mut base_args: Vec<String>, session_id: Option<&str>) -> Vec<String> {
    if let Some(id) = session_id.map(str::trim).filter(|id| !id.is_empty()) {
        base_args.push("--resume".to_string());
        base_args.push(id.to_string());
    }
    base_args
}

fn fetch_latest_session_id() -> Option<String> {
    let port = fcode_protocol::profile::http_port();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let timeout = Duration::from_millis(800);
    let mut stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let request = format!(
        "GET /api/v1/sessions HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut buf = Vec::new();
    stream.take(256 * 1024).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let (_, body) = text.split_once("\r\n\r\n")?;
    parse_latest_session_id(body)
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

fn launch_tui() {
    let (program, base_args) = resolve_tui_command();
    let latest_session = fetch_latest_session_id();
    let args = build_tui_args_with_resume(base_args, latest_session.as_deref());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        let mut wt = std::process::Command::new("wt.exe");
        wt.arg(&program).args(&args);
        if wt.spawn().is_ok() {
            return;
        }
        let mut cmd = std::process::Command::new(&program);
        cmd.args(&args).creation_flags(CREATE_NEW_CONSOLE);
        if let Err(error) = cmd.spawn() {
            eprintln!("fcode-desktop: failed to launch TUI in terminal: {error}");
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
            Ok(child) => reap_child(child),
            Err(error) => {
                eprintln!("fcode-desktop: failed to launch Terminal for TUI: {error}");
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
                return;
            }
        }
        eprintln!("fcode-desktop: no terminal emulator found to launch TUI");
    }
}

/// Install the system tray icon and context menu. Returns `Ok(())` even when
/// the host environment does not provide a tray watcher so startup never fails.
pub fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let open = MenuItem::with_id(app, MENU_OPEN, "Open fcode", true, None::<&str>)?;
    let hide = MenuItem::with_id(
        app,
        MENU_HIDE,
        "Minimize to tray (Lightweight)",
        true,
        None::<&str>,
    )?;
    let lightweight = CheckMenuItem::with_id(
        app,
        MENU_LIGHTWEIGHT,
        "Lightweight tray mode (unload UI when hidden)",
        true,
        LIGHTWEIGHT_MODE.load(Ordering::SeqCst),
        None::<&str>,
    )?;
    let tui = MenuItem::with_id(
        app,
        MENU_TUI,
        "Continue latest session in Terminal (TUI)",
        true,
        None::<&str>,
    )?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, "Quit fcode", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &hide, &lightweight, &tui, &sep, &quit])?;
    let lightweight_toggle = lightweight.clone();

    let mut builder = TrayIconBuilder::with_id("fcode-tray")
        .menu(&menu)
        .tooltip("fcode")
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            MENU_OPEN => restore_main_window(app),
            MENU_HIDE => hide_main_window(app),
            MENU_LIGHTWEIGHT => {
                let next = !LIGHTWEIGHT_MODE.load(Ordering::SeqCst);
                LIGHTWEIGHT_MODE.store(next, Ordering::SeqCst);
                let _ = lightweight_toggle.set_checked(next);
            }
            MENU_TUI => launch_tui(),
            MENU_QUIT => {
                QUIT_REQUESTED.store(true, Ordering::SeqCst);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                restore_main_window(tray.app_handle());
            }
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
}
