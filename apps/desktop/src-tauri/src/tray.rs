// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Multi-platform system tray integration for fcode Desktop.
//!
//! Uses Tauri v2's native `tray-icon` (Windows notification area, macOS menu
//! bar, Linux StatusNotifierItem/AppIndicator) and degrades gracefully on
//! headless or Wayland sessions without a tray watcher.

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

const MENU_OPEN: &str = "tray_open";
const MENU_HIDE: &str = "tray_hide";
const MENU_TUI: &str = "tray_tui";
const MENU_QUIT: &str = "tray_quit";

fn restore_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

fn launch_tui() {
    let binary = if cfg!(windows) {
        "fcode-tui.exe"
    } else {
        "fcode-tui"
    };
    let candidate = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(binary)))
        .filter(|path| path.is_file());
    let mut command = match candidate {
        Some(path) => std::process::Command::new(path),
        None => {
            let mut cmd = std::process::Command::new("fcode");
            cmd.arg("tui");
            cmd
        }
    };
    let _ = command.spawn();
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
    let tui = MenuItem::with_id(app, MENU_TUI, "Continue in Terminal (TUI)", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, "Quit fcode", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &hide, &tui, &sep, &quit])?;

    let mut builder = TrayIconBuilder::with_id("fcode-tray")
        .menu(&menu)
        .tooltip("fcode")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_OPEN => restore_main_window(app),
            MENU_HIDE => hide_main_window(app),
            MENU_TUI => launch_tui(),
            MENU_QUIT => app.exit(0),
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

    if let Err(error) = builder.build(app) {
        eprintln!("fcode-desktop: system tray unavailable: {error}");
    }
    Ok(())
}
