// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";

const root = path.resolve(import.meta.dirname, "..");
const read = (relative) => fs.readFileSync(path.join(root, relative), "utf8");
const en = JSON.parse(read("src/i18n/en.json"));
const tr = JSON.parse(read("src/i18n/tr.json"));
const trayRs = read("src-tauri/src/tray.rs");
const libRs = read("src-tauri/src/lib.rs");
const mainTs = read("src/main.ts");

const TRAY_KEYS = [
  "tray.menu.open",
  "tray.menu.popover",
  "tray.menu.hide",
  "tray.menu.lightweight",
  "tray.menu.tuiLatest",
  "tray.menu.quit",
  "tray.sessions.title",
  "tray.sessions.empty",
  "tray.status.running",
  "tray.status.awaitingApproval",
  "tray.status.idle",
  "tray.action.openDesktop",
  "tray.action.continueTui",
  "tray.popover.title",
  "tray.popover.refresh",
  "tray.popover.empty",
  "tray.popover.approval",
  "tray.popover.approved",
  "tray.popover.failed",
  "tray.popover.loading",
  "tray.notification.turnFinished.title",
  "tray.notification.turnFinished.body",
  "tray.notification.approval.title",
  "tray.notification.approval.body",
  "tray.notification.sessionFallback",
];

function placeholders(value) {
  return [...String(value).matchAll(/\{([^{}]+)\}/g)]
    .map((match) => match[1])
    .sort();
}

test("EN and TR dictionaries contain every tray key with matching placeholders", () => {
  for (const key of TRAY_KEYS) {
    assert.equal(typeof en[key], "string", `missing EN key ${key}`);
    assert.equal(typeof tr[key], "string", `missing TR key ${key}`);
    assert.ok(en[key].trim().length > 0, `empty EN value for ${key}`);
    assert.ok(tr[key].trim().length > 0, `empty TR value for ${key}`);
    assert.deepEqual(placeholders(en[key]), placeholders(tr[key]), `placeholder mismatch for ${key}`);
  }
});

test("tray status labels carry the required indicators in both locales", () => {
  for (const dictionary of [en, tr]) {
    assert.ok(dictionary["tray.status.running"].startsWith("●"));
    assert.ok(dictionary["tray.status.awaitingApproval"].startsWith("◆"));
    assert.ok(dictionary["tray.status.idle"].startsWith("○"));
  }
});

test("tray menu exposes up to five dynamic sessions with per-session actions", () => {
  assert.ok(trayRs.includes("const MAX_TRAY_SESSIONS: usize = 5;"));
  assert.ok(trayRs.includes("SESSION_OPEN_PREFIX"));
  assert.ok(trayRs.includes("SESSION_TUI_PREFIX"));
  assert.ok(trayRs.includes("strings.action_open_desktop"));
  assert.ok(trayRs.includes("strings.action_continue_tui"));
  assert.ok(trayRs.includes("sessions.truncate(MAX_TRAY_SESSIONS)"));
  assert.ok(trayRs.includes("tray.set_menu(Some(menu))"));
  assert.ok(trayRs.includes("fn session_menu_action(menu_id: &str)"));
  assert.ok(trayRs.includes("session_menu_action(other)"));
  assert.match(trayRs, /Some\(SessionMenuAction::OpenDesktop\(id\)\) => \{[\s\S]*?open_session_in_desktop_blocking/);
  assert.match(trayRs, /Some\(SessionMenuAction::ContinueTui\(id\)\) => \{[\s\S]*?continue_session_in_tui/);
});

test("tray refresh is event-driven with no idle timer polling", () => {
  assert.ok(!trayRs.includes("setInterval"), "tray.rs must not install a polling timer");
  assert.ok(trayRs.includes("pub fn refresh_sessions"));
  assert.ok(trayRs.includes("button: MouseButton::Right"));
  assert.ok(trayRs.includes("button_state: MouseButtonState::Down"));
  assert.ok(trayRs.includes("tray-popover-refresh"));
});

test("tray includes EN/TR localization and native background notifications", () => {
  assert.ok(trayRs.includes("const STRINGS_EN: TrayStrings"));
  assert.ok(trayRs.includes("const STRINGS_TR: TrayStrings"));
  assert.ok(trayRs.includes("enum TrayLocale"));
  assert.ok(trayRs.includes("notify-send"));
  assert.ok(trayRs.includes("osascript"));
  assert.ok(trayRs.includes("ToastNotificationManager"));
  assert.ok(trayRs.includes("pub fn notify_background"));
  assert.ok(trayRs.includes("is_main_hidden"));
});

test("compact tray quick-popover supports one-click approvals and session actions", () => {
  assert.ok(trayRs.includes("window-popover"));
  assert.ok(trayRs.includes("index.html?popover=1"));
  assert.ok(trayRs.includes("always_on_top(true)"));
  assert.ok(trayRs.includes("skip_taskbar(true)"));
  assert.ok(mainTs.includes('get("popover") === "1"'));
  assert.ok(mainTs.includes("bootPopover"));
  assert.ok(mainTs.includes('apiGet<{ sessions?: Array<Record<string, unknown>> }>("/api/v1/sessions")'));
  assert.ok(mainTs.includes("/approvals"));
  assert.ok(mainTs.includes('decision:'));
  assert.ok(mainTs.includes("tray-popover-refresh"));
  assert.ok(mainTs.includes("traySessionAction"));
  assert.ok(mainTs.includes("tray-state".replace("state", "open-session")) || mainTs.includes("tray-open-session"));
});

test("desktop background transitions notify the Rust tray bridge only when hidden", () => {
  assert.ok(mainTs.includes("observeBackgroundActivity"));
  assert.ok(mainTs.includes("document.hidden"));
  assert.ok(mainTs.includes("trayNotifyBackground"));
  assert.ok(mainTs.includes('"approval_required"'));
  assert.ok(mainTs.includes('"turn_finished"'));
  assert.ok(mainTs.includes("traySetLocale"));
  assert.ok(mainTs.includes("trayRefresh"));
});

test("Rust bridge registers tray commands and exports them through specta", () => {
  for (const command of [
    "tray_set_locale",
    "tray_refresh",
    "tray_session_action",
    "tray_notify_background",
  ]) {
    assert.ok(libRs.includes(`fn ${command}(`), `missing command ${command}`);
    assert.ok(libRs.includes(`${command},`), `command ${command} must be registered in collect_commands`);
  }
  assert.ok(libRs.includes("tray::set_locale"));
  assert.ok(libRs.includes("tray::setup"));
});

test("tray rust bridge uses installed app identity and off-thread commands", () => {
  assert.ok(trayRs.includes("app.config().identifier"));
  assert.ok(trayRs.includes("FCODE_NOTIFY_APP_ID"));
  assert.ok(trayRs.includes("spawn_blocking"));
  assert.match(libRs, /async fn tray_set_locale\(/);
  assert.match(libRs, /async fn tray_refresh\(/);
  assert.match(libRs, /async fn tray_session_action\(/);
  assert.match(libRs, /async fn tray_notify_background\(/);
  assert.ok(libRs.includes("refresh_sessions_off_thread"));
});
