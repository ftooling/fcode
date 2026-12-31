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
const fa = JSON.parse(read("src/i18n/fa.json"));
const trayRs = read("src-tauri/src/tray.rs");
const libRs = read("src-tauri/src/lib.rs");
const mainTs = read("src/main.ts");
const storeTs = read("src/state/store.ts");
const trayActivityTs = read("src/lib/tray-activity.ts");
const traySessionTs = read("src/lib/tray-session.ts");
const bindingsTs = read("src/bindings.ts");
const mockDaemonTs = read("e2e/mock-daemon.mjs");

const require = createRequire(new URL("package.json", import.meta.url).href);
const ts = require("typescript");

function loadTsModule(relative, stubs = null) {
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
  let transformed = outputText;
  if (stubs) {
    transformed = transformed.replace(/import\s[^;\n]*?from\s+["']([^"']+)["'];?/g, (statement, spec) => {
      if (!(spec in stubs)) return "";
      const names = /\{([^}]+)\}/.exec(statement)?.[1] ?? "";
      const bound = names
        .split(",")
        .map((part) => part.trim().split(/\s+as\s+/).pop()?.trim())
        .filter(Boolean)
        .join(", ");
      return `const { ${bound} } = globalThis.__fcodeStubs[${JSON.stringify(spec)}];`;
    });
  }
  transformed = transformed
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const factory = new Function(`"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`);
  const previous = globalThis.__fcodeStubs;
  if (stubs) globalThis.__fcodeStubs = stubs;
  try {
    return factory();
  } finally {
    if (stubs) globalThis.__fcodeStubs = previous;
  }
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

test("EN, TR, and FA dictionaries contain every tray key with matching placeholders", () => {
  for (const key of TRAY_KEYS) {
    assert.equal(typeof en[key], "string", `missing EN key ${key}`);
    assert.equal(typeof tr[key], "string", `missing TR key ${key}`);
    assert.equal(typeof fa[key], "string", `missing FA key ${key}`);
    assert.ok(en[key].trim().length > 0, `empty EN value for ${key}`);
    assert.ok(tr[key].trim().length > 0, `empty TR value for ${key}`);
    assert.ok(fa[key].trim().length > 0, `empty FA value for ${key}`);
    assert.deepEqual(placeholders(en[key]), placeholders(tr[key]), `TR placeholder mismatch for ${key}`);
    assert.deepEqual(placeholders(en[key]), placeholders(fa[key]), `FA placeholder mismatch for ${key}`);
  }
});

test("tray status labels carry the required indicators in all locales", () => {
  for (const dictionary of [en, tr, fa]) {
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
  assert.ok(trayRs.includes("for session in menu_sessions(sessions)"));
  assert.ok(trayRs.includes("sessions.len().min(MAX_TRAY_SESSIONS)"));
  assert.ok(!trayRs.includes("sessions.truncate(MAX_TRAY_SESSIONS)"));
  assert.ok(trayRs.includes("tray.set_menu(Some(menu))"));
  assert.ok(trayRs.includes("fn session_menu_action(menu_id: &str)"));
  assert.ok(trayRs.includes("session_menu_action(other)"));
  assert.match(trayRs, /Some\(SessionMenuAction::OpenDesktop\(id\)\) => \{[\s\S]*?open_session_in_desktop_blocking/);
  assert.match(trayRs, /Some\(SessionMenuAction::ContinueTui\(id\)\) => \{[\s\S]*?continue_session_in_tui/);
});

test("Rust tray monitor always remembers states and announces only while hidden", () => {
  assert.ok(!trayRs.includes("setInterval"), "tray.rs must not install a JS polling timer");
  assert.ok(trayRs.includes("pub fn refresh_sessions"));
  assert.ok(trayRs.includes("button: MouseButton::Right"));
  assert.ok(trayRs.includes("button_state: MouseButtonState::Down"));
  assert.ok(trayRs.includes("tray-popover-refresh"));
  assert.ok(trayRs.includes("start_background_monitor"));
  assert.ok(trayRs.includes("BackgroundMonitor"));
  assert.ok(trayRs.includes("let hidden = is_hidden_from_ordinary_windows(&app);"));
  assert.ok(trayRs.includes("monitor.observe(&sessions, hidden)"));
  assert.ok(trayRs.includes('filter(|(label, _)| label != POPOVER_LABEL)'));
  assert.ok(!trayRs.includes("There is deliberately no background timer"));
  const setupBody = trayRs.slice(trayRs.indexOf("pub fn setup(app: &AppHandle)"));
  const monitorCall = setupBody.indexOf("start_background_monitor(app);");
  const linuxCheck = setupBody.indexOf("linux_tray_library_available()");
  assert.ok(
    monitorCall >= 0 && monitorCall < linuxCheck,
    "background monitor must start before the Linux tray early return",
  );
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

test("tray includes EN/TR/FA localization and native background notifications", () => {
  assert.ok(trayRs.includes("const STRINGS_EN: TrayStrings"));
  assert.ok(trayRs.includes("const STRINGS_TR: TrayStrings"));
  assert.ok(trayRs.includes('include_str!("../../src/i18n/fa.json")'));
  assert.ok(trayRs.includes("enum TrayLocale"));
  assert.ok(trayRs.includes("TrayLocale::Fa"));
  assert.ok(trayRs.includes("rebuild_menu_on_locale_change"));
  assert.ok(trayRs.includes("popover.set_title"));
  assert.ok(trayRs.includes("notify-send"));
  assert.ok(trayRs.includes("osascript"));
  assert.ok(trayRs.includes("ToastNotificationManager"));
  assert.ok(trayRs.includes("pub fn notify_background"));
  assert.match(
    trayRs,
    /pub fn notify_background\([\s\S]*?if !is_hidden_from_ordinary_windows\(app\) \{\s*return Ok\(false\);/,
  );
  assert.ok(!trayRs.includes("fn is_main_hidden"));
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

test("Rust monitor is the only background notification source", () => {
  assert.ok(!mainTs.includes("observeBackgroundActivity"));
  assert.ok(!mainTs.includes("trayNotifyBackground"));
  assert.ok(!trayActivityTs.includes("TrayActivityTracker"));
  assert.ok(trayRs.includes("fn background_notices("));
  assert.ok(trayRs.includes("BackgroundMonitor"));
  assert.ok(trayRs.includes("start_background_monitor"));
  assert.ok(mainTs.includes("traySetLocale"));
  assert.ok(mainTs.includes("trayRefresh"));
});

test("Rust bridge registers tray commands and exports them through specta", () => {
  for (const command of [
    "tray_set_locale",
    "tray_refresh",
    "tray_session_action",
  ]) {
    assert.ok(libRs.includes(`fn ${command}(`), `missing command ${command}`);
    assert.ok(libRs.includes(`${command},`), `command ${command} must be registered in collect_commands`);
  }
  assert.ok(!libRs.includes("fn tray_notify_background("));
  assert.ok(!bindingsTs.includes("trayNotifyBackground"));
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
  assert.equal(popover.POPOVER_RECENT_EVENT_LIMIT, 200);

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
  assert.ok(mainTs.includes("/events?after_seq="));
  assert.ok(!mainTs.includes("apiGet<TraySnapshot>"));
});

test("popover scans older journal pages only when the session awaits approval", async () => {
  const popover = loadTsModule("src/lib/tray-popover.ts");
  const older = [
    {
      seq: 25,
      kind: { type: "approval_requested", data: { approval_id: "approval-old", summary: "old tool" } },
    },
  ];
  const pageCalls = [];
  const pending = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    awaitingApproval: true,
    fetchRecent: async () => [{ seq: 1200, kind: { type: "assistant_message", data: {} } }],
    fetchPage: async (afterSeq, limit) => {
      pageCalls.push([afterSeq, limit]);
      return afterSeq === 0 ? older : [];
    },
  });
  assert.deepEqual(pending, { approvalId: "approval-old", summary: "old tool" });
  assert.deepEqual(pageCalls[0], [0, popover.POPOVER_EVENT_PAGE_SIZE]);

  const idleCalls = [];
  const idle = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    awaitingApproval: false,
    fetchRecent: async () => [{ seq: 1200, kind: { type: "assistant_message", data: {} } }],
    fetchPage: async (afterSeq, limit) => {
      idleCalls.push([afterSeq, limit]);
      return older;
    },
  });
  assert.equal(idle, null);
  assert.deepEqual(idleCalls, []);

  const idleWithoutFlag = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    fetchRecent: async () => [],
    fetchPage: async () => older,
  });
  assert.equal(idleWithoutFlag, null);

  const resolvedOld = await popover.loadPendingApproval({
    fallbackSummary: "tool call",
    snapshot: { summary: { status: "awaiting_approval", last_seq: 40 } },
    fetchRecent: async () => [],
    fetchPage: async (afterSeq) => afterSeq === 0
      ? [
          ...older,
          { seq: 30, kind: { type: "approval_resolved", data: { approval_id: "approval-old" } } },
        ]
      : [],
  });
  assert.equal(resolvedOld, null);
  assert.ok(mainTs.includes("fetchPage: async (afterSeq, limit)"));
  assert.ok(mainTs.includes("awaitingApproval"));
  assert.match(mainTs, /session\.status === "awaiting"/);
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

test("hidden idle ticks skip API polling while active or pending sessions keep refreshing", () => {
  const activity = loadTsModule("src/lib/tray-activity.ts");
  const tick = (hidden, pending, approvalPending) => {
    let polled = 0;
    activity.runSessionPollTick({
      hidden,
      pending,
      approvalPending,
      poll: () => {
        polled += 1;
      },
    });
    return polled;
  };
  assert.equal(tick(true, false, false), 0);
  assert.equal(tick(true, true, false), 1);
  assert.equal(tick(true, false, true), 1);
  assert.equal(tick(false, false, false), 1);
  assert.ok(mainTs.includes("runSessionPollTick({"));
});

test("tray locale changes sync from the shared locale path and update the popover", () => {
  assert.match(storeTs, /export function persistLocale[\s\S]*?traySetLocale\(locale\)[\s\S]*?\n\}/);
  assert.ok(storeTs.includes("traySetLocale(locale)"));
  assert.ok(libRs.includes("tray::notify_locale_changed"));
  assert.ok(libRs.includes("tray::rebuild_menu_on_locale_change"));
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
  assert.ok(!libRs.includes("tray_notify_background"));
  assert.ok(libRs.includes("refresh_sessions_off_thread"));
});

test("tray menu updates run on the main thread and popover creation happens there too", () => {
  assert.match(trayRs, /fn apply_menu_if_changed[\s\S]*?app\.run_on_main_thread\(move \|\|/);
  assert.ok(trayRs.includes("fn run_on_main_thread_blocking"));
  assert.ok(trayRs.includes("fn toggle_popover_on_main"));
  assert.ok(trayRs.includes("fn open_session_in_desktop_on_main"));
  assert.ok(!trayRs.includes("POPOVER_TOGGLE_LOCK"));
  assert.ok(!trayRs.includes("POPOVER_WINDOW_LOCK"));
  assert.ok(!trayRs.includes("MAIN_WINDOW_LOCK"));
  assert.ok(trayRs.includes("fn should_destroy_popover_on_last_window("));
  assert.ok(libRs.includes("tray::on_window_destroyed(app, &label)"));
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
  assert.match(
    mainTs,
    /const pendingTraySession = commands[\s\S]{0,260}?traySessions\.request\(sessionId\)/,
  );
  assert.ok(mainTs.includes("await pendingTraySession;"));
  assert.ok(mainTs.includes("await traySessions.drain();"));
  assert.ok(mainTs.includes("createStartupSelection"));
  assert.match(mainTs, /startupCandidates: \(\) =>/);
  assert.match(mockDaemonTs, /if \(command === "tray_take_pending_session"\) return null;/);
  assert.match(
    mainTs,
    /listen<string>\("tray-open-session",[\s\S]{0,260}?traySessions\.request\(sessionId\)/,
  );
  assert.doesNotMatch(
    mainTs,
    /trayTakePendingSession\(\)[\s\S]{0,240}?void switchSession\(sessionId\)/,
  );
  assert.doesNotMatch(
    mainTs,
    /listen<string>\("tray-open-session",[\s\S]{0,280}?trayAckPendingSession\(sessionId\)[\s\S]{0,120}?switchSession\(sessionId\)/,
  );
});

test("tray session coordinator keeps a pick until the daemon opens it and only then acks", async () => {
  assert.ok(mainTs.includes("createTraySessionCoordinator"));
  assert.ok(traySessionTs.includes("isDaemonOnline"));
  const { createTraySessionCoordinator: create } = loadTsModule("src/lib/tray-session.ts");
  let online = false;
  let current = null;
  const switches = [];
  const acks = [];
  let failSwitch = true;
  let epoch = 0;
  const coordinator = create({
    isDaemonOnline: () => online,
    isWorkspaceRestored: () => true,
    currentSession: () => current,
    selectionEpoch: () => epoch,
    switchSession: async (id) => {
      switches.push(id);
      if (failSwitch) throw new Error("daemon offline");
      current = id;
    },
    ack: async (id) => {
      acks.push(id);
    },
  });

  await coordinator.request("ses-picked");
  assert.equal(coordinator.hasRequest(), true);
  assert.equal(coordinator.hasPending(), true);
  assert.deepEqual(switches, []);
  assert.deepEqual(acks, []);

  online = true;
  assert.equal(await coordinator.drain(), false);
  assert.deepEqual(switches, ["ses-picked"]);
  assert.deepEqual(acks, []);
  assert.equal(coordinator.hasPending(), true);

  failSwitch = false;
  assert.equal(await coordinator.drain(), true);
  assert.deepEqual(switches, ["ses-picked", "ses-picked"]);
  assert.deepEqual(acks, ["ses-picked"]);
  assert.equal(coordinator.hasPending(), false);
  assert.equal(coordinator.hasRequest(), true);

  const offlineCoordinator = create({
    isDaemonOnline: () => false,
    isWorkspaceRestored: () => true,
    currentSession: () => null,
    selectionEpoch: () => epoch,
    switchSession: async () => {
      throw new Error("must not switch while offline");
    },
    ack: async () => {
      throw new Error("must not ack while offline");
    },
  });
  await offlineCoordinator.request("ses-later");
  assert.equal(offlineCoordinator.hasPending(), true);
  assert.equal(offlineCoordinator.hasRequest(), true);
});

test("a newer explicit selection discards a kept tray request", async () => {
  const { createTraySessionCoordinator: create } = loadTsModule("src/lib/tray-session.ts");
  let online = true;
  let current = "ses-old";
  let epoch = 0;
  const switches = [];
  const acks = [];
  let failSwitch = true;
  const coordinator = create({
    isDaemonOnline: () => online,
    isWorkspaceRestored: () => true,
    currentSession: () => current,
    selectionEpoch: () => epoch,
    switchSession: async (id) => {
      switches.push(id);
      epoch += 1;
      if (failSwitch) throw new Error("daemon offline");
      current = id;
    },
    ack: async (id) => {
      acks.push(id);
    },
  });

  await coordinator.request("ses-a");
  assert.equal(coordinator.hasPending(), true);
  assert.deepEqual(switches, ["ses-a"]);

  // The user selects another session after the failed tray attempt.
  current = "ses-b";
  epoch += 1;
  failSwitch = false;
  assert.equal(await coordinator.drain(), false);
  assert.deepEqual(switches, ["ses-a"]);
  assert.deepEqual(acks, ["ses-a"]);
  assert.equal(coordinator.hasPending(), false);

  // The same happens when the user creates a new draft.
  failSwitch = true;
  await coordinator.request("ses-c");
  assert.equal(coordinator.hasPending(), true);
  current = null;
  epoch += 1;
  failSwitch = false;
  assert.equal(await coordinator.drain(), false);
  assert.deepEqual(switches, ["ses-a", "ses-c"]);
  assert.deepEqual(acks, ["ses-a", "ses-c"]);
  assert.equal(coordinator.hasPending(), false);
});

test("permanent session errors clear the tray request and surface the failure", async () => {
  const tray = loadTsModule("src/lib/tray-session.ts");
  assert.equal(tray.isPermanentSessionError({ status: 404 }), true);
  assert.equal(tray.isPermanentSessionError({ status: 404, retryable: true }), false);
  assert.equal(tray.isPermanentSessionError({ status: 503 }), false);
  assert.equal(tray.isPermanentSessionError({ status: 408 }), false);
  assert.equal(tray.isPermanentSessionError({ status: 429 }), false);
  assert.equal(tray.isPermanentSessionError(new Error("daemon HTTP 404: missing")), true);
  assert.equal(tray.isPermanentSessionError(new Error("daemon offline")), false);
  assert.equal(
    tray.isPermanentSessionError(Object.assign(new Error("session missing"), {
      code: "SessionNotFound",
      details: "daemon HTTP 404: missing",
    })),
    true,
  );

  const { createTraySessionCoordinator: create } = tray;
  let online = true;
  let current = null;
  let epoch = 0;
  let status = 404;
  const switches = [];
  const acks = [];
  const reported = [];
  const coordinator = create({
    isDaemonOnline: () => online,
    isWorkspaceRestored: () => true,
    currentSession: () => current,
    selectionEpoch: () => epoch,
    switchSession: async (id) => {
      switches.push(id);
      epoch += 1;
      if (status === 404) {
        throw Object.assign(new Error("session not found"), { status: 404 });
      }
      if (status === 503) {
        throw Object.assign(new Error("daemon unavailable"), { status: 503 });
      }
      current = id;
    },
    ack: async (id) => {
      acks.push(id);
    },
    reportError: (error) => {
      reported.push(String(error));
    },
  });

  await coordinator.request("ses-deleted");
  assert.equal(coordinator.hasPending(), false);
  assert.deepEqual(switches, ["ses-deleted"]);
  assert.deepEqual(acks, ["ses-deleted"]);
  assert.equal(reported.length, 1);
  assert.match(reported[0], /session not found/);
  assert.equal(await coordinator.drain(), false);
  assert.deepEqual(switches, ["ses-deleted"]);
  assert.equal(reported.length, 1);

  // Transient failures stay queued and retry on the next drain.
  status = 503;
  await coordinator.request("ses-kept");
  assert.equal(coordinator.hasPending(), true);
  assert.deepEqual(switches, ["ses-deleted", "ses-kept"]);
  assert.deepEqual(acks, ["ses-deleted"]);
  assert.equal(reported.length, 1);
  status = 0;
  assert.equal(await coordinator.drain(), true);
  assert.equal(current, "ses-kept");
  assert.deepEqual(switches, ["ses-deleted", "ses-kept", "ses-kept"]);
  assert.deepEqual(acks, ["ses-deleted", "ses-kept"]);
  assert.equal(coordinator.hasPending(), false);
});

test("a newer queued tray request acknowledges the id it replaces", async () => {
  const { createTraySessionCoordinator: create } = loadTsModule("src/lib/tray-session.ts");
  let online = false;
  const acks = [];
  const coordinator = create({
    isDaemonOnline: () => online,
    isWorkspaceRestored: () => true,
    currentSession: () => null,
    selectionEpoch: () => 0,
    switchSession: async () => {
      throw new Error("must not switch while offline");
    },
    ack: async (id) => {
      acks.push(id);
    },
  });

  await coordinator.request("ses-first");
  await coordinator.request("ses-second");
  await Promise.resolve();
  assert.deepEqual(acks, ["ses-first"]);
  assert.equal(coordinator.hasPending(), true);
});

test("a newer tray request is not stranded when the superseded attempt fails", async () => {
  const { createTraySessionCoordinator: create } = loadTsModule("src/lib/tray-session.ts");
  let online = true;
  let current = "ses-old";
  let epoch = 0;
  let failFirst = null;
  const switches = [];
  const acks = [];
  const coordinator = create({
    isDaemonOnline: () => online,
    isWorkspaceRestored: () => true,
    currentSession: () => current,
    selectionEpoch: () => epoch,
    switchSession: (id) => {
      switches.push(id);
      if (id === "ses-a") {
        return new Promise((_, reject) => {
          failFirst = reject;
        });
      }
      epoch += 1;
      current = id;
      return Promise.resolve();
    },
    ack: async (id) => {
      acks.push(id);
    },
  });

  const first = coordinator.request("ses-a");
  await Promise.resolve();
  const second = coordinator.request("ses-b");
  failFirst(new Error("daemon offline"));
  await Promise.all([first, second]);
  assert.deepEqual(switches, ["ses-a", "ses-b"]);
  assert.equal(current, "ses-b");
  assert.equal(coordinator.hasPending(), false);
  assert.deepEqual(acks, ["ses-a", "ses-b"]);
});

test("a user selection while restoration is pending supersedes a queued tray pick", async () => {
  const { createTraySessionCoordinator: create } = loadTsModule("src/lib/tray-session.ts");
  let restored = false;
  let current = "ses-old";
  let epoch = 0;
  const switches = [];
  const acks = [];
  const coordinator = create({
    isDaemonOnline: () => true,
    isWorkspaceRestored: () => restored,
    currentSession: () => current,
    selectionEpoch: () => epoch,
    switchSession: async (id) => {
      switches.push(id);
      epoch += 1;
      current = id;
    },
    ack: async (id) => {
      acks.push(id);
    },
  });

  assert.equal(await coordinator.request("ses-picked"), false);
  assert.equal(coordinator.hasPending(), true);

  // The user selects another session before restoration finishes.
  current = "ses-user";
  epoch += 1;
  restored = true;
  assert.equal(await coordinator.drain(), false);
  assert.equal(current, "ses-user");
  assert.deepEqual(switches, []);
  assert.deepEqual(acks, ["ses-picked"]);
  assert.equal(coordinator.hasPending(), false);
});

test("tray requests wait for startup workspace restoration on the immediate path", async () => {
  const { createTraySessionCoordinator: create } = loadTsModule("src/lib/tray-session.ts");
  let online = true;
  let restored = false;
  let current = null;
  let epoch = 0;
  const switches = [];
  const acks = [];
  const coordinator = create({
    isDaemonOnline: () => online,
    isWorkspaceRestored: () => restored,
    currentSession: () => current,
    selectionEpoch: () => epoch,
    switchSession: async (id) => {
      switches.push(id);
      epoch += 1;
      current = id;
    },
    ack: async (id) => {
      acks.push(id);
    },
  });

  assert.equal(await coordinator.request("ses-startup"), false);
  assert.equal(coordinator.hasPending(), true);
  assert.equal(coordinator.hasRequest(), true);
  assert.deepEqual(switches, []);
  assert.deepEqual(acks, []);

  assert.equal(await coordinator.drain(), false);
  assert.deepEqual(switches, []);
  assert.deepEqual(acks, []);

  restored = true;
  assert.equal(await coordinator.drain(), true);
  assert.deepEqual(switches, ["ses-startup"]);
  assert.deepEqual(acks, ["ses-startup"]);
  assert.equal(coordinator.hasPending(), false);
});

test("startup gates tray coordinator until workspace restoration completes", () => {
  assert.match(mainTs, /isWorkspaceRestored: \(\) => workspaceRestored/);
  assert.match(mainTs, /selectionEpoch: \(\) => state\.selectionEpoch/);
  const restoreAt = mainTs.indexOf("await startupSelection.restoreWorkspace();");
  const restoredAt = mainTs.indexOf("workspaceRestored = true;", restoreAt);
  const drainAt = mainTs.indexOf("await traySessions.drain();");
  assert.ok(restoreAt >= 0);
  assert.ok(restoredAt > restoreAt);
  assert.ok(drainAt > restoredAt);
});

test("startup restoration retries after daemon return and opens a queued tray session", async () => {
  const { createTraySessionCoordinator: create } = loadTsModule("src/lib/tray-session.ts");
  const { createStartupRestoreGate } = loadTsModule("src/lib/startup-restore.ts");
  let daemonUp = false;
  let online = false;
  let current = null;
  let epoch = 0;
  const switches = [];
  const acks = [];
  const offline = [];
  const failures = [];
  let coordinator;
  const gate = createStartupRestoreGate({
    checkDaemon: async () => {
      if (!daemonUp) throw new Error("daemon offline");
    },
    restore: async () => {
      online = true;
    },
    onOffline: (_error, final) => {
      offline.push(final);
      online = false;
    },
    onFailure: (error) => {
      failures.push(String(error));
    },
    onReady: async () => {
      await coordinator.drain();
    },
  });
  coordinator = create({
    isDaemonOnline: () => online,
    isWorkspaceRestored: () => gate.isRestored(),
    currentSession: () => current,
    selectionEpoch: () => epoch,
    switchSession: async (id) => {
      switches.push(id);
      epoch += 1;
      current = id;
    },
    ack: async (id) => {
      acks.push(id);
    },
  });

  await coordinator.request("ses-picked");
  assert.equal(await gate.run(), false);
  assert.equal(gate.isRestored(), false);
  assert.equal(coordinator.hasPending(), true);
  assert.deepEqual(switches, []);
  assert.deepEqual(acks, []);
  assert.deepEqual(offline, [false]);

  daemonUp = true;
  assert.equal(await gate.run(), true);
  assert.equal(gate.isRestored(), true);
  assert.deepEqual(switches, ["ses-picked"]);
  assert.deepEqual(acks, ["ses-picked"]);
  assert.deepEqual(failures, []);
  assert.equal(coordinator.hasPending(), false);
});

test("startup restoration releases tray picks after a final failure", async () => {
  const { createStartupRestoreGate } = loadTsModule("src/lib/startup-restore.ts");
  let daemonUp = false;
  let restoreFails = true;
  const offline = [];
  const failures = [];
  const ready = [];
  const gate = createStartupRestoreGate({
    checkDaemon: async () => {
      if (!daemonUp) throw new Error("daemon offline");
    },
    restore: async () => {
      if (restoreFails) throw new Error("workspace unavailable");
    },
    onOffline: (_error, final) => {
      offline.push(final);
    },
    onFailure: (error) => {
      failures.push(String(error));
    },
    onReady: () => {
      ready.push(true);
    },
  });

  assert.equal(await gate.run(), false);
  assert.equal(gate.isRestored(), false);
  assert.deepEqual(offline, [false]);

  daemonUp = true;
  assert.equal(await gate.run(), true);
  assert.equal(gate.isRestored(), true);
  assert.deepEqual(failures, ["Error: workspace unavailable"]);
  assert.deepEqual(ready, []);

  // The tray unblocked, and a later recovery still finishes restoration.
  restoreFails = false;
  assert.equal(await gate.run(), true);
  assert.deepEqual(failures, ["Error: workspace unavailable"]);
  assert.deepEqual(ready, [true]);
});

test("a late restoration keeps the session chosen from the tray or by the user", async () => {
  const { createStartupSelection } = loadTsModule("src/lib/startup-restore.ts");
  const { createTraySessionCoordinator } = loadTsModule("src/lib/tray-session.ts");
  let restored = false;
  let online = true;
  let current = null;
  let epoch = 0;
  let cwd = "/workspace/original";
  const opened = [];
  const switches = [];
  const acks = [];
  let drafts = 0;
  const coordinator = createTraySessionCoordinator({
    isDaemonOnline: () => online,
    isWorkspaceRestored: () => restored,
    currentSession: () => current,
    selectionEpoch: () => epoch,
    switchSession: async (id) => {
      switches.push(id);
      epoch += 1;
      current = id;
      cwd = "/workspace/picked";
    },
    ack: async (id) => {
      acks.push(id);
    },
  });
  const selection = createStartupSelection({
    startupEpoch: epoch,
    selectionEpoch: () => epoch,
    hasTrayRequest: () => coordinator.hasRequest(),
    routeWorkspace: "/workspace/routed",
    currentWorkspace: () => cwd,
    openWorkspace: async (path) => {
      opened.push(path);
      cwd = path;
      drafts += 1;
    },
    startupCandidates: () => ["ses-routed"],
    hasSession: () => true,
    currentSession: () => current,
    switchSession: async (id) => {
      switches.push(id);
      epoch += 1;
      current = id;
    },
    newDraft: () => {
      drafts += 1;
      epoch += 1;
      current = null;
    },
  });

  await coordinator.request("ses-picked");
  await selection.restoreWorkspace();
  assert.deepEqual(opened, []);
  assert.equal(drafts, 0);
  restored = true;
  assert.equal(await coordinator.drain(), true);
  await selection.applyStartupSession();
  assert.equal(current, "ses-picked");
  assert.deepEqual(switches, ["ses-picked"]);
  assert.deepEqual(acks, ["ses-picked"]);
  assert.deepEqual(opened, []);
  assert.equal(drafts, 0);

  // A user selection made while a reconnect restoration is in flight also wins.
  current = "ses-user";
  epoch += 1;
  cwd = "/workspace/user";
  const retrySelection = createStartupSelection({
    startupEpoch: 0,
    selectionEpoch: () => epoch,
    hasTrayRequest: () => coordinator.hasRequest(),
    routeWorkspace: "/workspace/routed",
    currentWorkspace: () => cwd,
    openWorkspace: async (path) => {
      opened.push(path);
    },
    startupCandidates: () => ["ses-routed"],
    hasSession: () => true,
    currentSession: () => current,
    switchSession: async (id) => {
      switches.push(id);
    },
    newDraft: () => {
      drafts += 1;
    },
  });
  await retrySelection.restoreWorkspace();
  await retrySelection.applyStartupSession();
  assert.equal(current, "ses-user");
  assert.deepEqual(opened, []);
  assert.equal(drafts, 0);
  assert.deepEqual(switches, ["ses-picked"]);
});

test("clicking New session while the daemon is still away wins over startup restoration", async () => {
  const { createStartupRestoreGate, createStartupSelection } =
    loadTsModule("src/lib/startup-restore.ts");
  let epoch = 0;
  let current = "ses-A";
  let cwd = "/workspace/original";
  let daemonUp = false;
  const opened = [];
  const switches = [];
  let drafts = 0;
  const selection = createStartupSelection({
    startupEpoch: 0,
    selectionEpoch: () => epoch,
    hasTrayRequest: () => false,
    routeWorkspace: "/workspace/routed",
    currentWorkspace: () => cwd,
    openWorkspace: async (path) => {
      opened.push(path);
      cwd = path;
      drafts += 1;
    },
    startupCandidates: () => ["ses-A"],
    hasSession: () => true,
    currentSession: () => current,
    switchSession: async (id) => {
      switches.push(id);
      epoch += 1;
      current = id;
    },
    newDraft: () => {
      drafts += 1;
      epoch += 1;
      current = null;
    },
  });
  const gate = createStartupRestoreGate({
    checkDaemon: async () => {
      if (!daemonUp) throw new Error("daemon offline");
    },
    restore: async () => {
      await selection.restoreWorkspace();
    },
    onOffline: () => {},
    onFailure: () => {},
    onReady: async () => {
      await selection.applyStartupSession();
    },
  });
  assert.equal(await gate.run(), false);

  // The user clicks New session while the daemon is still offline.
  drafts += 1;
  epoch += 1;
  current = null;

  daemonUp = true;
  assert.equal(await gate.run(), true);
  assert.deepEqual(opened, []);
  assert.deepEqual(switches, []);
  assert.equal(cwd, "/workspace/original");
  assert.equal(current, null);
  assert.equal(drafts, 1, "startup must not add a draft after the user's click");
});

const nextWorkspaceTick = () => new Promise((resolve) => setTimeout(resolve, 10));

function routedSshParser(raw) {
  if (String(raw) === "/workspace/routed") {
    return {
      kind: "ssh",
      isRemote: true,
      envId: "ssh:dev",
      name: "dev",
      posixPath: "/srv/app",
      rawPath: "ssh:dev:/srv/app",
    };
  }
  return {
    kind: "local",
    isRemote: false,
    envId: "local",
    name: "",
    posixPath: "",
    rawPath: String(raw),
  };
}

function createWorkspaceActionsHarness(options = {}) {
  const { createSelectionQueue } = loadTsModule("src/lib/selection-queue.ts");
  const state = {
    session: "ses-old",
    sessionSummary: null,
    sessionSpend: null,
    sessionMcp: null,
    sessionStatus: "idle",
    selectionEpoch: 0,
    pending: false,
    cwd: "/workspace/original",
    branch: "main",
    title: "test",
    activeEnvironmentId: "local",
    discoveredEnvironments: [],
    workspaceFiles: [],
    discoveredRepos: [],
    selectedRepoPath: null,
    loadingMemory: false,
    ...(options.state ?? {}),
  };
  const storage = new Map();
  globalThis.localStorage = {
    getItem: (key) => (storage.has(key) ? storage.get(key) : null),
    setItem: (key, value) => storage.set(key, String(value)),
    removeItem: (key) => storage.delete(key),
    clear: () => storage.clear(),
  };
  const apiGetCalls = [];
  const apiPostCalls = [];
  let apiGetImpl = options.apiGet ?? (async () => ({}));
  let apiPostImpl = options.apiPost ?? (async () => ({}));
  let selectWorkspaceImpl = options.selectWorkspace ?? (async (path) => ({ cwd: path, branch: "main" }));
  let draftCalls = 0;
  const newDraftStub = (draftOptions = {}) => {
    draftCalls += 1;
    if (!draftOptions.preserveSelectionEpoch) state.selectionEpoch += 1;
    state.session = null;
  };
  const stubs = {
    "@tauri-apps/plugin-dialog": { open: async () => null },
    "../api/client": {
      apiGet: async (path) => {
        apiGetCalls.push(path);
        return apiGetImpl(path);
      },
      apiPost: async (path, body) => {
        apiPostCalls.push({ path, body });
        return apiPostImpl(path, body);
      },
      isTauri: () => Boolean(options.isTauri),
      selectWorkspace: (path) => selectWorkspaceImpl(path),
    },
    "../components/importer-modal": { openImporterModal: () => {} },
    "../components/session-info": {
      copyResumeCommand: () => {},
      copySessionDetails: () => {},
      copySessionId: () => {},
      copySessionTranscript: () => {},
      openSessionInfo: () => {},
    },
    "../i18n": { t: (key) => key },
    "../lib/format": {
      displayWorkspacePath: (value) => String(value),
      modelWithEffort: (model) => model,
      workspaceName: (path) => String(path).split("/").filter(Boolean).pop() ?? "",
    },
    "../lib/selection-queue": { selectionQueue: createSelectionQueue() },
    "../ui/remote-browser": { openRemoteBrowserModal: () => {} },
    "./store": {
      state,
      dismissWorkspace: () => {},
      rememberWorkspace: () => {},
    },
    "./actions-context": {
      el: () => ({ textContent: "", placeholder: "", hidden: false }),
      hooks: {
        renderWorkspaceTabs: () => {},
        renderChat: () => {},
        renderSidePanel: () => {},
        toast: () => {},
      },
      syncWindowTitle: () => {},
    },
    "./actions-settings": { refreshCatalog: async () => {} },
    "./actions-session": {
      newDraft: newDraftStub,
      refreshSessionMcp: async () => {},
      switchSession: async () => {},
      syncSelectedRepoToDaemon: async () => {},
    },
    "./environments": {
      parseWorkspaceEnvironment: options.parseWorkspaceEnvironment ?? ((raw) => ({
        kind: "local",
        isRemote: false,
        envId: "local",
        name: "",
        posixPath: "",
        rawPath: String(raw),
      })),
      remoteWorkspacePath: (_id, _name, path) => path,
      wslUncPath: (_name, path) => String(path),
    },
  };
  const actions = loadTsModule("src/state/actions-workspace.ts", stubs);
  return {
    actions,
    state,
    storage,
    apiGetCalls,
    apiPostCalls,
    draftCalls: () => draftCalls,
    newDraft: newDraftStub,
    setApiGet: (fn) => {
      apiGetImpl = fn;
    },
    setApiPost: (fn) => {
      apiPostImpl = fn;
    },
    setSelectWorkspace: (fn) => {
      selectWorkspaceImpl = fn;
    },
  };
}

test("selection queue lets a user choice replace waiting startup work", async () => {
  const { createSelectionQueue } = loadTsModule("src/lib/selection-queue.ts");
  const queue = createSelectionQueue();
  let releaseStartup;
  let startupMutated = false;
  let userRan = false;
  const startup = queue.runStartup({ scope: ["workspace", "environment", "session"] }, async (context) => {
    await new Promise((resolve) => {
      releaseStartup = resolve;
    });
    if (context.cancelled()) return;
    startupMutated = true;
  });
  assert.ok(releaseStartup, "startup task should be waiting");
  const user = queue.runUser({ scope: "workspace" }, (context) => {
    assert.equal(context.cancelled(), false);
    userRan = true;
  });
  await user;
  assert.equal(userRan, true);
  releaseStartup();
  await startup;
  assert.equal(startupMutated, false);
});

test("selection queue skips startup work queued after a user task", async () => {
  const { createSelectionQueue } = loadTsModule("src/lib/selection-queue.ts");
  const queue = createSelectionQueue();
  let releaseUser;
  let startupRan = false;
  const user = queue.runUser({ scope: "session" }, async () => {
    await new Promise((resolve) => {
      releaseUser = resolve;
    });
  });
  assert.equal(queue.hasUserTask(), true);
  const startup = queue.runStartup({ scope: "environment" }, () => {
    startupRan = true;
  });
  assert.equal(await startup, undefined);
  assert.equal(startupRan, false);
  releaseUser();
  await user;
  assert.equal(queue.isIdle(), true);
});

test("sync user choice cancels queued session work but keeps other scopes", async () => {
  const { createSelectionQueue } = loadTsModule("src/lib/selection-queue.ts");
  const queue = createSelectionQueue();
  let releaseActive;
  let activeSawCancelled = false;
  let queuedSessionRan = false;
  let queuedEnvironmentRan = false;
  const active = queue.runUser({ scope: "session" }, async (context) => {
    await new Promise((resolve) => {
      releaseActive = resolve;
    });
    activeSawCancelled = context.cancelled();
  });
  const queuedSession = queue.runUser({ scope: "session" }, () => {
    queuedSessionRan = true;
  });
  const queuedEnvironment = queue.runUser({ scope: "environment" }, () => {
    queuedEnvironmentRan = true;
  });
  queue.noteUserChoice("session");
  assert.equal(await queuedSession, undefined);
  await queuedEnvironment;
  assert.equal(queuedSessionRan, false);
  assert.equal(queuedEnvironmentRan, true);
  releaseActive();
  await nextWorkspaceTick();
  await active;
  assert.equal(activeSawCancelled, true);
});

test("a session picked while openWorkspace waits is kept (issue 160)", async () => {
  const { createStartupSelection } = loadTsModule("src/lib/startup-restore.ts");
  let selectStarted;
  let releaseSelect;
  const started = new Promise((resolve) => {
    selectStarted = resolve;
  });
  const selectedPaths = [];
  const harness = createWorkspaceActionsHarness({
    selectWorkspace: (path) => {
      selectedPaths.push(path);
      if (path === "/workspace/routed") {
        selectStarted();
        return new Promise((resolve) => {
          releaseSelect = () => resolve({ cwd: path, branch: "main" });
        });
      }
      return Promise.resolve({ cwd: path, branch: "main" });
    },
  });
  const switches = [];
  const selection = createStartupSelection({
    startupEpoch: harness.state.selectionEpoch,
    selectionEpoch: () => harness.state.selectionEpoch,
    hasTrayRequest: () => false,
    routeWorkspace: "/workspace/routed",
    currentWorkspace: () => harness.state.cwd,
    openWorkspace: (path, options) =>
      harness.actions.openWorkspace(path, { preserveSelectionEpoch: true, ...options }),
    startupCandidates: () => ["ses-routed"],
    hasSession: () => true,
    currentSession: () => harness.state.session,
    switchSession: async (id) => {
      switches.push(id);
      harness.state.selectionEpoch += 1;
      harness.state.session = id;
    },
    newDraft: () => {
      harness.newDraft();
    },
  });

  const restoring = selection.restoreWorkspace();
  await started;
  // The user picks session B while openWorkspace is still waiting.
  harness.state.session = "ses-B";
  harness.state.selectionEpoch = 1;
  releaseSelect();
  await restoring;
  await selection.applyStartupSession();

  assert.deepEqual(selectedPaths, ["/workspace/routed", "/workspace/original"]);
  assert.equal(harness.state.cwd, "/workspace/original");
  assert.equal(harness.state.session, "ses-B");
  assert.equal(harness.draftCalls(), 0);
  assert.deepEqual(switches, []);
});

test("user environment choice during a cancelled restore is kept", async () => {
  let releaseRoute;
  let daemonActive = "local";
  const harness = createWorkspaceActionsHarness({
    parseWorkspaceEnvironment: routedSshParser,
    apiPost: async (path, body) => {
      if (path === "/api/v1/environments/active") {
        daemonActive = String(body?.id ?? "");
        if (body?.id === "ssh:dev") {
          await new Promise((resolve) => {
            releaseRoute = resolve;
          });
        }
      }
      return {};
    },
  });
  const restoring = harness.actions.openWorkspace("/workspace/routed", {
    preserveSelectionEpoch: true,
    selectionSource: "startup",
  });
  for (let attempt = 0; attempt < 20 && !releaseRoute; attempt += 1) await nextWorkspaceTick();
  assert.ok(releaseRoute, "environment sync should be pending");
  assert.equal(harness.state.activeEnvironmentId, "local");

  harness.state.selectionEpoch = 1;
  await harness.actions.selectEnvironment("ssh:other");
  assert.equal(harness.state.activeEnvironmentId, "ssh:other");
  assert.equal(harness.storage.get("fcode-environment"), "ssh:other");
  releaseRoute();
  await restoring;
  for (let attempt = 0; attempt < 20; attempt += 1) await nextWorkspaceTick();
  assert.equal(harness.state.cwd, "/workspace/original");
  assert.equal(harness.state.activeEnvironmentId, "ssh:other");
  assert.equal(harness.storage.get("fcode-environment"), "ssh:other");
  assert.equal(daemonActive, "ssh:other");
  const activePosts = harness.apiPostCalls
    .filter((call) => call.path === "/api/v1/environments/active")
    .map((call) => call.body.id);
  assert.deepEqual(activePosts, ["ssh:dev", "ssh:other", "ssh:other"]);
});

test("cancelled startup restore never binds the startup environment to a newer session", async () => {
  let releaseRoute;
  const harness = createWorkspaceActionsHarness({
    parseWorkspaceEnvironment: routedSshParser,
    apiPost: async (path, body) => {
      if (path === "/api/v1/environments/active" && body?.id === "ssh:dev") {
        await new Promise((resolve) => {
          releaseRoute = resolve;
        });
      }
      return {};
    },
  });
  const restoring = harness.actions.openWorkspace("/workspace/routed", {
    preserveSelectionEpoch: true,
    selectionSource: "startup",
  });
  for (let attempt = 0; attempt < 20 && !releaseRoute; attempt += 1) await nextWorkspaceTick();
  assert.ok(releaseRoute, "environment sync should be pending");
  harness.state.session = "ses-new";
  harness.state.selectionEpoch = 1;
  releaseRoute();
  await restoring;
  assert.equal(harness.state.cwd, "/workspace/original");
  assert.equal(harness.state.activeEnvironmentId, "local");
  assert.equal(harness.state.session, "ses-new");
  const bound = harness.apiPostCalls.filter((call) => call.path.includes("/environment"));
  assert.equal(
    bound.some((call) => call.path.includes("/sessions/ses-new/") || call.body?.environment_id === "ssh:dev"),
    false,
  );
});

test("a newer user workspace selection replaces a waiting startup workspace", async () => {
  let releaseFirst;
  const selectedPaths = [];
  const harness = createWorkspaceActionsHarness({
    selectWorkspace: (path) => {
      selectedPaths.push(path);
      if (path === "/workspace/routed") {
        return new Promise((resolve) => {
          releaseFirst = () => resolve({ cwd: path, branch: "main" });
        });
      }
      return Promise.resolve({ cwd: path, branch: "main" });
    },
  });
  const restoring = harness.actions.openWorkspace("/workspace/routed", {
    preserveSelectionEpoch: true,
    selectionSource: "startup",
  });
  for (let attempt = 0; attempt < 20 && !releaseFirst; attempt += 1) await nextWorkspaceTick();
  assert.ok(releaseFirst, "startup workspace selection should be pending");
  const opening = harness.actions.openWorkspace("/workspace/user");
  await nextWorkspaceTick();
  releaseFirst();
  await Promise.all([restoring, opening]);
  assert.deepEqual(selectedPaths, ["/workspace/routed", "/workspace/user"]);
  assert.equal(harness.state.cwd, "/workspace/user");
});

test("cancelled workspace restore reconciles native workspace after selection", async () => {
  let releaseEnv;
  let activePosts = 0;
  let nativeWorkspace = "/workspace/original";
  const harness = createWorkspaceActionsHarness({
    selectWorkspace: async (path) => {
      nativeWorkspace = path;
      return { cwd: path, branch: "main" };
    },
    apiPost: async (path) => {
      if (path === "/api/v1/environments/active") {
        activePosts += 1;
        if (activePosts === 1) {
          await new Promise((resolve) => {
            releaseEnv = resolve;
          });
        }
      }
      return {};
    },
  });
  const restoring = harness.actions.openWorkspace("/workspace/startup", {
    preserveSelectionEpoch: true,
    selectionSource: "startup",
  });
  for (let attempt = 0; attempt < 20 && !releaseEnv; attempt += 1) await nextWorkspaceTick();
  assert.ok(releaseEnv, "environment sync should be pending");
  assert.equal(nativeWorkspace, "/workspace/startup");
  harness.state.selectionEpoch = 1;
  releaseEnv();
  await restoring;
  assert.equal(harness.state.cwd, "/workspace/original");
  assert.equal(nativeWorkspace, "/workspace/original");
});

test("cancelled deferred environment sync reconciles completed daemon write", async () => {
  let releaseRoute;
  let daemonActive = "local";
  const harness = createWorkspaceActionsHarness({
    parseWorkspaceEnvironment: routedSshParser,
    apiPost: async (path, body) => {
      if (path === "/api/v1/environments/active") {
        daemonActive = String(body?.id ?? "");
        if (body?.id === "ssh:dev") {
          await new Promise((resolve) => {
            releaseRoute = resolve;
          });
        }
      }
      return {};
    },
  });
  const restoring = harness.actions.openWorkspace("/workspace/routed", {
    preserveSelectionEpoch: true,
    selectionSource: "startup",
  });
  for (let attempt = 0; attempt < 20 && !releaseRoute; attempt += 1) await nextWorkspaceTick();
  assert.ok(releaseRoute, "environment sync should be pending");
  assert.equal(daemonActive, "ssh:dev");
  harness.state.selectionEpoch = 1;
  releaseRoute();
  await restoring;
  assert.equal(harness.state.activeEnvironmentId, "local");
  assert.equal(harness.storage.get("fcode-environment"), undefined);
  assert.equal(daemonActive, "local");
});

test("cancelled environment intents reconcile to the current UI selection", async () => {
  const holds = new Map();
  const activePosts = [];
  let daemonActive = "local";
  const parseEnv = (raw) => {
    if (raw === "/workspace/a") {
      return {
        kind: "ssh",
        isRemote: true,
        envId: "ssh:a",
        name: "a",
        posixPath: "/srv/a",
        rawPath: "ssh:a:/srv/a",
      };
    }
    if (raw === "/workspace/b") {
      return {
        kind: "ssh",
        isRemote: true,
        envId: "ssh:b",
        name: "b",
        posixPath: "/srv/b",
        rawPath: "ssh:b:/srv/b",
      };
    }
    return {
      kind: "local",
      isRemote: false,
      envId: "local",
      name: "",
      posixPath: "",
      rawPath: String(raw),
    };
  };
  const harness = createWorkspaceActionsHarness({
    parseWorkspaceEnvironment: parseEnv,
    apiPost: async (path, body) => {
      if (path === "/api/v1/environments/active") {
        const id = String(body?.id ?? "");
        activePosts.push(id);
        daemonActive = id;
        if (id === "ssh:a" || id === "ssh:b") {
          await new Promise((resolve) => {
            holds.set(id, resolve);
          });
        }
      }
      return {};
    },
  });
  const restoringA = harness.actions.openWorkspace("/workspace/a", {
    preserveSelectionEpoch: true,
    selectionSource: "startup",
  });
  for (let attempt = 0; attempt < 20 && !holds.has("ssh:a"); attempt += 1) {
    await nextWorkspaceTick();
  }
  assert.ok(holds.has("ssh:a"), "startup environment write should be pending");
  const openingB = harness.actions.openWorkspace("/workspace/b");
  for (let attempt = 0; attempt < 20 && !holds.has("ssh:b"); attempt += 1) {
    await nextWorkspaceTick();
  }
  assert.ok(holds.has("ssh:b"), "second environment write should be pending");
  assert.equal(harness.state.activeEnvironmentId, "local");

  harness.newDraft();
  holds.get("ssh:b")();
  await openingB;
  holds.get("ssh:a")();
  await restoringA;
  for (let attempt = 0; attempt < 5; attempt += 1) await nextWorkspaceTick();

  assert.equal(daemonActive, "local");
  assert.equal(harness.state.activeEnvironmentId, "local");
  assert.equal(activePosts.at(-1), "local");
});

test("committed startup environment intent stays authoritative after an epoch bump", async () => {
  let releaseS1;
  let localPostCount = 0;
  let daemonActive = "local";
  const activePosts = [];
  const parseEnv = (raw) => {
    if (String(raw) === "/workspace/b") {
      return {
        kind: "ssh",
        isRemote: true,
        envId: "ssh:b",
        name: "b",
        posixPath: "/srv/b",
        rawPath: "ssh:b:/srv/b",
      };
    }
    return {
      kind: "local",
      isRemote: false,
      envId: "local",
      name: "",
      posixPath: "",
      rawPath: String(raw),
    };
  };
  const harness = createWorkspaceActionsHarness({
    parseWorkspaceEnvironment: parseEnv,
    apiPost: async (path, body) => {
      if (path === "/api/v1/environments/active") {
        const id = String(body?.id ?? "");
        activePosts.push(id);
        daemonActive = id;
        if (id === "local") {
          localPostCount += 1;
          if (localPostCount === 1) {
            await new Promise((resolve) => {
              releaseS1 = resolve;
            });
          }
        }
      }
      return {};
    },
  });

  // S1: boot startup sync for local pauses at its daemon write.
  const restoringS1 = harness.actions.syncEnvironmentForWorkspace("/workspace/local");
  for (let attempt = 0; attempt < 20 && !releaseS1; attempt += 1) {
    await nextWorkspaceTick();
  }
  assert.ok(releaseS1, "S1 should be pending on its daemon write");

  // S2: user selects ssh:b and completes.
  await harness.actions.selectEnvironment("ssh:b");
  assert.equal(harness.state.activeEnvironmentId, "ssh:b");
  assert.equal(daemonActive, "ssh:b");

  // S3: boot startup sync for local completes and commits UI + daemon state.
  await harness.actions.syncEnvironmentForWorkspace("/workspace/local");
  assert.equal(harness.state.activeEnvironmentId, "local");
  assert.equal(daemonActive, "local");

  // A later New session bumps the epoch, invalidating S3's epoch predicate.
  harness.newDraft();

  // S1 resumes and reconciles; it must not revert daemon to older ssh:b.
  releaseS1();
  await restoringS1;
  for (let attempt = 0; attempt < 10; attempt += 1) await nextWorkspaceTick();
  assert.equal(harness.state.activeEnvironmentId, "local");
  assert.equal(daemonActive, "local");
  assert.equal(activePosts.at(-1), "local");
});

test("desktop boot retries startup restoration on reconnect and ends the block", async () => {
  const { createStartupRestoreGate, withDaemonReconnect } = loadTsModule("src/lib/startup-restore.ts");
  assert.ok(mainTs.includes("createStartupRestoreGate"));
  assert.ok(mainTs.includes("withDaemonReconnect"));
  assert.match(mainTs, /if \(final\) workspaceRestored = true;/);
  assert.match(mainTs, /onFailure:[\s\S]*?workspaceRestored = true;/);

  let daemonUp = false;
  let restoreCalls = 0;
  let drainCalls = 0;
  let invalidated = 0;
  let restored;
  const restoreFinished = new Promise((resolve) => {
    restored = resolve;
  });
  const gate = createStartupRestoreGate({
    checkDaemon: async () => {
      if (!daemonUp) throw new Error("daemon offline");
    },
    restore: async () => {
      restoreCalls += 1;
      restored();
    },
    onOffline: () => {},
    onFailure: () => {},
    onReady: () => {},
  });
  assert.equal(await gate.run(), false);

  let registered;
  const register = (hooks) => {
    registered = hooks;
  };
  register(withDaemonReconnect({}, {
    startupGate: gate,
    traySessions: {
      drain: async () => {
        drainCalls += 1;
        return false;
      },
    },
    invalidate: () => {
      invalidated += 1;
    },
  }));
  assert.equal(typeof registered.onDaemonConnectionChanged, "function");
  registered.onDaemonConnectionChanged(false);
  assert.equal(invalidated, 1);
  assert.equal(restoreCalls, 0);
  assert.equal(drainCalls, 0);

  daemonUp = true;
  registered.onDaemonConnectionChanged(true);
  await restoreFinished;
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(restoreCalls, 1);
  assert.equal(gate.isRestored(), true);
  assert.equal(drainCalls, 1);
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
