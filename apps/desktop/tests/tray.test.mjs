// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import assert from "node:assert/strict";
import fs from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import test from "node:test";

const root = path.resolve(import.meta.dirname, "..");
const read = (relative) => fs.readFileSync(path.join(root, relative), "utf8");
const en = JSON.parse(read("src/i18n/en.json"));
const tr = JSON.parse(read("src/i18n/tr.json"));
const trayRs = read("src-tauri/src/tray.rs");
const libRs = read("src-tauri/src/lib.rs");
const mainTs = read("src/main.ts");
const storeTs = read("src/state/store.ts");
const trayActivityTs = read("src/lib/tray-activity.ts");
const bindingsTs = read("src/bindings.ts");
const mockDaemonTs = read("e2e/mock-daemon.mjs");

const require = createRequire(new URL("package.json", import.meta.url).href);
const ts = require("typescript");

function loadTsModule(relative) {
  const source = read(relative);
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.ESNext,
    },
    fileName: relative,
  });
  const exportNames = new Set();
  for (const match of outputText.matchAll(
    /export\s+(?:async\s+)?(?:function|const|let|var|class)\s+([A-Za-z_$][\w$]*)/g,
  )) {
    exportNames.add(match[1]);
  }
  const transformed = outputText
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const factory = new Function(`"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`);
  return factory();
}

const TRAY_KEYS = [
  "tray.menu.open",
  "tray.menu.popover",
  "tray.menu.hide",
  "tray.menu.lightweight",
  "tray.menu.tuiLatest",
  "tray.menu.quit",
  "tray.sessions.title",
  "tray.sessions.empty",
  "tray.sessions.unavailable",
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

test("Rust tray monitor runs only while the main WebView is absent", () => {
  assert.ok(!trayRs.includes("setInterval"), "tray.rs must not install a JS polling timer");
  assert.ok(trayRs.includes("pub fn refresh_sessions"));
  assert.ok(trayRs.includes("button: MouseButton::Right"));
  assert.ok(trayRs.includes("button_state: MouseButtonState::Down"));
  assert.ok(trayRs.includes("tray-popover-refresh"));
  assert.ok(trayRs.includes("start_background_monitor"));
  assert.ok(trayRs.includes("BackgroundMonitor"));
  assert.match(trayRs, /get_webview_window\("main"\)\.is_some\(\)/);
  assert.ok(!trayRs.includes("There is deliberately no background timer"));
});

test("tray session fetch failures keep the cache and render an unavailable item", () => {
  assert.ok(trayRs.includes("fn fetch_http_body(base: &str, path: &str)"));
  assert.ok(trayRs.includes("fn http_body_from_response"));
  assert.ok(trayRs.includes("fn fetch_tray_sessions() -> Result<Vec<TraySession>, ()>"));
  assert.ok(trayRs.includes("fn update_session_cache"));
  assert.ok(trayRs.includes("MENU_SESSIONS_UNAVAILABLE"));
  assert.ok(trayRs.includes("sessions_unavailable"));
  assert.ok(trayRs.includes("build_tray_menu(app, &sessions, sessions_unavailable)"));
});

test("tray popover opens on the clicked icon monitor inside its work area", () => {
  assert.match(
    trayRs,
    /TrayIconEvent::Click \{\s*button: MouseButton::Left,\s*button_state: MouseButtonState::Up,\s*position,/,
  );
  assert.ok(trayRs.includes("monitor_from_point"));
  assert.ok(trayRs.includes("work_area()"));
  assert.ok(trayRs.includes("monitor_for_click"));
  assert.ok(trayRs.includes("position_popover_window(app, &window, click_point)"));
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
  assert.ok(trayRs.includes('const POPOVER_LABEL: &str = "tray-popover";'));
  assert.ok(!trayRs.includes("window-popover"));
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
  assert.ok(trayActivityTs.includes('"approval_required"'));
  assert.ok(trayActivityTs.includes('"turn_finished"'));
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

test("popover styles allow scrolling and prioritize active sessions before truncation", () => {
  const popover = loadTsModule("src/lib/tray-popover.ts");
  assert.match(popover.POPOVER_BODY_STYLE, /overflow-y:\s*auto/);
  assert.ok(mainTs.includes("POPOVER_BODY_STYLE"));
  const sessions = popover.buildPopoverSessions([
    { id: "idle-1", title: "Idle one", status: "idle" },
    { id: "idle-2", title: "Idle two", status: "idle" },
    { id: "idle-3", title: "Idle three", status: "idle" },
    { id: "idle-4", title: "Idle four", status: "idle" },
    { id: "idle-5", title: "Idle five", status: "idle" },
    { id: "run-6", title: "Running", status: "active" },
    { id: "ask-7", title: "Approval", status: "awaiting_approval" },
  ]);
  assert.deepEqual(
    sessions.map((session) => session.id),
    ["ask-7", "run-6", "idle-1", "idle-2", "idle-3"],
  );
  assert.ok(mainTs.includes("buildPopoverSessions(data.sessions"));
});

test("popover approval replay reads one bounded recent window from the tail endpoint", async () => {
  const popover = loadTsModule("src/lib/tray-popover.ts");
  const popoverSource = read("src/lib/tray-popover.ts");
  assert.equal(popover.POPOVER_RECENT_EVENT_LIMIT, 200);
  assert.ok(!popoverSource.includes("while (cursor < targetSeq)"));
  assert.ok(!popoverSource.includes("fetchPage"));

  const calls = [];
  const pending = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    fetchRecent: async (limit) => {
      calls.push(limit);
      return [
        {
          seq: 59999,
          kind: {
            type: "approval_requested",
            data: { approval_id: "approval-101", summary: "run command" },
          },
        },
        { seq: 60000, kind: { type: "assistant_message", data: {} } },
      ];
    },
  });
  assert.deepEqual(calls, [200]);
  assert.deepEqual(pending, { approvalId: "approval-101", summary: "run command" });

  const resolved = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    fetchRecent: async () => [
      {
        seq: 59999,
        kind: { type: "approval_requested", data: { approval_id: "approval-1", summary: "old" } },
      },
      { seq: 60000, kind: { type: "approval_resolved", data: { approval_id: "approval-1" } } },
    ],
  });
  assert.equal(resolved, null);

  const outsideWindow = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    fetchRecent: async () => [
      { seq: 60000, kind: { type: "assistant_message", data: {} } },
    ],
  });
  assert.equal(outsideWindow, null);

  assert.ok(mainTs.includes("loadPendingApproval("));
  assert.ok(mainTs.includes("/events?tail=true&limit="));
  assert.ok(!mainTs.includes("/events?after_seq="));
  assert.ok(!mainTs.includes("apiGet<TraySnapshot>"));
});

test("popover approval replay preserves pending and resolved tail semantics", async () => {
  const popover = loadTsModule("src/lib/tray-popover.ts");
  const firstApproval = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    events: [
      {
        seq: 101,
        kind: {
          type: "approval_requested",
          data: { approval_id: "approval-101", summary: "run command" },
        },
      },
    ],
  });
  assert.deepEqual(firstApproval, { approvalId: "approval-101", summary: "run command" });

  const secondApproval = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    events: [
      {
        seq: 101,
        kind: { type: "approval_requested", data: { approval_id: "approval-101", summary: "one" } },
      },
      { seq: 102, kind: { type: "approval_resolved", data: { approval_id: "approval-101" } } },
      {
        seq: 103,
        kind: { type: "approval_requested", data: { approval_id: "approval-103", summary: "two" } },
      },
    ],
  });
  assert.deepEqual(secondApproval, { approvalId: "approval-103", summary: "two" });

  const unrelatedResolution = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    events: [
      {
        seq: 101,
        kind: { type: "approval_requested", data: { approval_id: "approval-101", summary: "one" } },
      },
      { seq: 102, kind: { type: "approval_resolved", data: { approval_id: "approval-other" } } },
    ],
  });
  assert.deepEqual(unrelatedResolution, { approvalId: "approval-101", summary: "one" });

  const wrappedSnapshot = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    snapshot: {
      session: { summary: { last_seq: 101 } },
      events: [
        {
          seq: 101,
          kind: { type: "approval_requested", data: { approval_id: "approval-101", summary: "wrapped" } },
        },
      ],
    },
  });
  assert.deepEqual(wrappedSnapshot, { approvalId: "approval-101", summary: "wrapped" });
});

test("hidden idle ticks observe completion before skipping API polling", () => {
  const activity = loadTsModule("src/lib/tray-activity.ts");
  const tracker = new activity.TrayActivityTracker();
  const active = tracker.observe({
    hidden: true,
    active: true,
    approvalPending: false,
    approvalId: "",
    sessionId: "ses-1",
    title: "Fix tray",
  });
  assert.equal(active.refresh, true);
  assert.equal(active.notice, null);
  const finished = tracker.observe({
    hidden: true,
    active: false,
    approvalPending: false,
    approvalId: "",
    sessionId: "ses-1",
    title: "Fix tray",
  });
  assert.equal(finished.notice?.kind, "turn_finished");
  assert.equal(finished.notice?.sessionId, "ses-1");

  let observed = 0;
  let polled = 0;
  activity.runSessionPollTick({
    hidden: true,
    pending: false,
    approvalPending: false,
    observe: () => {
      observed += 1;
    },
    poll: () => {
      polled += 1;
    },
  });
  assert.equal(observed, 1);
  assert.equal(polled, 0);
  assert.ok(mainTs.includes("runSessionPollTick({"));
});

test("tray locale changes sync from the shared locale path and update the popover", () => {
  assert.match(storeTs, /export function persistLocale[\s\S]*?traySetLocale\(locale\)[\s\S]*?\n\}/);
  assert.ok(libRs.includes("tray::notify_locale_changed"));
  assert.ok(trayRs.includes("tray-locale-changed"));
  assert.ok(mainTs.includes('listen<string>("tray-locale-changed"'));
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

test("hidden completion notices re-arm per new active period and follow session switches", () => {
  const activity = loadTsModule("src/lib/tray-activity.ts");
  const tracker = new activity.TrayActivityTracker();
  const base = { hidden: true, approvalPending: false, approvalId: "", sessionId: "ses-1", title: "Fix tray" };
  tracker.observe({ ...base, active: true });
  const first = tracker.observe({ ...base, active: false });
  assert.equal(first.notice?.kind, "turn_finished");
  const repeat = tracker.observe({ ...base, active: false });
  assert.equal(repeat.notice, null);
  tracker.observe({ ...base, active: true });
  const second = tracker.observe({ ...base, active: false });
  assert.equal(second.notice?.kind, "turn_finished");

  const switcher = new activity.TrayActivityTracker();
  switcher.observe({ ...base, active: true });
  const other = switcher.observe({ ...base, active: false, sessionId: "ses-2" });
  assert.equal(other.notice, null);

  const approvalTracker = new activity.TrayActivityTracker();
  const asked = approvalTracker.observe({
    ...base, active: true, approvalPending: true, approvalId: "approval-1",
  });
  assert.equal(asked.notice?.kind, "approval_required");
  const askedAgain = approvalTracker.observe({
    ...base, active: true, approvalPending: true, approvalId: "approval-1",
  });
  assert.equal(askedAgain.notice, null);
});

test("popover suppresses approvals the user already resolved in this popover", () => {
  const popover = loadTsModule("src/lib/tray-popover.ts");
  const resolved = new Set(["approval-1"]);
  assert.equal(
    popover.filterResolvedApproval({ approvalId: "approval-1", summary: "old" }, resolved),
    null,
  );
  assert.deepEqual(
    popover.filterResolvedApproval({ approvalId: "approval-2", summary: "next" }, resolved),
    { approvalId: "approval-2", summary: "next" },
  );
  assert.equal(popover.filterResolvedApproval(null, resolved), null);
  assert.ok(mainTs.includes("filterResolvedApproval("));
  assert.ok(mainTs.includes("resolvedApprovals.add("));
});

test("tray session opens survive a main window that is still loading", () => {
  assert.match(trayRs, /fn remember_pending_session\(window_label: &str, session_id: &str\)/);
  assert.match(trayRs, /fn take_pending_session\(for_label: &str\) -> Option<String>/);
  assert.match(trayRs, /fn ack_pending_session\(label: &str, expected: &str\)/);
  assert.match(
    trayRs,
    /fn open_session_in_desktop_blocking[\s\S]*?remember_pending_session\(window\.label\(\), id\)/,
  );
  assert.match(libRs, /fn tray_take_pending_session\(window: Window\)/);
  assert.match(libRs, /fn tray_ack_pending_session\(window: Window, expected: String\)/);
  assert.ok(libRs.includes("tray_take_pending_session,"));
  assert.ok(libRs.includes("tray_ack_pending_session,"));
  assert.ok(bindingsTs.includes("trayTakePendingSession"));
  assert.ok(bindingsTs.includes("trayAckPendingSession"));
  assert.ok(mainTs.includes("trayTakePendingSession()"));
  assert.ok(mainTs.includes("trayAckPendingSession(sessionId)"));
});

test("pending tray request is scoped to its target window", () => {
  assert.match(trayRs, /PENDING_SESSION: Mutex<Option<\(String, String\)>>/);
  assert.match(
    trayRs,
    /fn take_pending_session\(for_label: &str\)[\s\S]*?label == for_label/,
  );
  assert.match(
    trayRs,
    /fn ack_pending_session\(label: &str, expected: &str\)[\s\S]*?l == label && s == expected/,
  );
  assert.match(libRs, /tray::take_pending_session\(window\.label\(\)\)/);
  assert.match(libRs, /tray::ack_pending_session\(window\.label\(\), &expected\)/);
});

test("startup applies the pending tray session once, ahead of the restored session", () => {
  assert.ok(mainTs.includes("startupPendingSession"));
  assert.match(mainTs, /const pendingTraySession = commands[\s\S]{0,220}?startupPendingSession = /);
  assert.ok(mainTs.includes("await pendingTraySession;"));
  assert.match(
    mainTs,
    /const startupCandidates = \[[\s\S]*?startupPendingSession,[\s\S]*?windowRoute\.session_id,[\s\S]*?storedActiveSession,\s*\]/,
  );
  assert.match(
    mainTs,
    /const linked = startupCandidates\.find\(\(candidate\) =>\s*state\.sessions\.some\(\(row\) => row\.id === candidate\),?\s*\)/,
  );
  assert.match(mockDaemonTs, /if \(command === "tray_take_pending_session"\) return null;/);
  assert.match(mainTs, /const epochBeforeStartupSelection = state\.selectionEpoch;/);
  assert.match(
    mainTs,
    /if \(state\.selectionEpoch === epochBeforeStartupSelection\)[\s\S]{0,340}?if \(linked && linked !== state\.session\) \{\s*await switchSession\(linked\);/,
  );
  assert.doesNotMatch(
    mainTs,
    /trayTakePendingSession\(\)[\s\S]{0,240}?void switchSession\(sessionId\)/,
  );
});

test("deciding an approval disables every sibling control before the POST and restores on failure", () => {
  const popover = loadTsModule("src/lib/tray-popover.ts");
  const buttons = [{ disabled: false }, { disabled: false }, { disabled: false }];
  const container = {
    querySelectorAll: (selector) => {
      assert.equal(selector, "button");
      return buttons;
    },
  };
  popover.markApprovalDecided(container);
  assert.ok(buttons.every((button) => button.disabled));

  const handlerStart = mainTs.indexOf('button.addEventListener("click", async () => {');
  const handlerEnd = mainTs.indexOf("container.append(label, row);", handlerStart);
  assert.ok(handlerStart >= 0 && handlerEnd > handlerStart);
  const handler = mainTs.slice(handlerStart, handlerEnd);
  const markIndex = handler.indexOf("markApprovalDecided(container)");
  const postIndex = handler.indexOf("await apiPost");
  assert.ok(markIndex >= 0, "click handler must call markApprovalDecided(container)");
  assert.ok(postIndex > markIndex, "all approval buttons must be disabled before apiPost");
  assert.match(
    handler.slice(handler.indexOf("catch (error)")),
    /querySelectorAll\("button"\)[\s\S]*?\.disabled = false/,
  );
});

test("popover window has its own isolated capability and context-menu lockdown", () => {
  const defaultCapability = JSON.parse(read("src-tauri/capabilities/default.json"));
  const popoverCapability = JSON.parse(read("src-tauri/capabilities/popover.json"));
  assert.deepEqual(popoverCapability.windows, ["tray-popover"]);
  assert.equal(popoverCapability.local, true);
  assert.deepEqual(popoverCapability.permissions, ["core:event:allow-listen"]);
  assert.ok(!defaultCapability.windows.includes("tray-popover"));
  assert.ok(
    !defaultCapability.windows.some((pattern) => {
      if (pattern === "tray-popover") return true;
      if (!pattern.endsWith("*")) return false;
      return "tray-popover".startsWith(pattern.slice(0, -1));
    }),
  );

  const popoverBoot = mainTs.slice(mainTs.indexOf("async function bootPopover"));
  assert.ok(popoverBoot.indexOf("installWebViewContextMenuLockdown();") >= 0);
});
