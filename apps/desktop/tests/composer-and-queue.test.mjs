// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Behavioural tests for the compact queue strip, image attachment markup,
// queue actions and ephemeral-workspace pruning. TypeScript modules are
// transpiled in memory; DOM and storage boundaries are stubbed explicitly.

import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const desktopRoot = new URL("..", import.meta.url);
const readSrc = (rel) => readFileSync(new URL(rel, desktopRoot), "utf8");

const require = createRequire(new URL("package.json", desktopRoot).href);
const ts = require("typescript");

function installGlobal(name, value) {
  Object.defineProperty(globalThis, name, {
    value,
    configurable: true,
    writable: true,
  });
}

function createStorage(initial = {}) {
  const values = new Map(Object.entries(initial));
  return {
    getItem: (key) => (values.has(key) ? values.get(key) : null),
    setItem: (key, value) => {
      values.set(key, String(value));
    },
    removeItem: (key) => {
      values.delete(key);
    },
    clear: () => values.clear(),
    key: (index) => [...values.keys()][index] ?? null,
    get length() {
      return values.size;
    },
  };
}

function loadTsModule(rel, stubs = {}) {
  const source = readSrc(rel);
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.ESNext,
    },
    fileName: rel,
  });

  const exportNames = new Set();
  for (const match of outputText.matchAll(
    /export\s+(?:async\s+)?(?:function|const|let|var|class)\s+([A-Za-z_$][\w$]*)/g,
  )) {
    exportNames.add(match[1]);
  }
  for (const match of outputText.matchAll(/export\s*\{([^}]+)\}/g)) {
    for (const part of match[1].split(",")) {
      const name = part.trim().split(/\s+as\s+/).pop()?.trim();
      if (name) exportNames.add(name);
    }
  }

  const transformed = outputText
    .replace(/import\s[^;\n]*?from\s+["']([^"']+)["'];?/g, (statement, spec) => {
      if (!(spec in stubs)) return "";
      const namedMatch = /\{([^}]+)\}/.exec(statement);
      if (namedMatch) {
        const bound = namedMatch[1]
          .split(",")
          .map((part) => part.trim().split(/\s+as\s+/).pop()?.trim())
          .filter(Boolean)
          .join(", ");
        return `const { ${bound} } = globalThis.__queueTestStubs[${JSON.stringify(spec)}];`;
      }
      const defaultMatch = /^import\s+([A-Za-z_$][\w$]*)\s+from\s+/.exec(statement.trim());
      if (defaultMatch) {
        return `const ${defaultMatch[1]} = globalThis.__queueTestStubs[${JSON.stringify(spec)}];`;
      }
      return "";
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const body = `"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`;
  const factory = new Function(body);
  const previous = globalThis.__queueTestStubs;
  globalThis.__queueTestStubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__queueTestStubs = previous;
  }
}

const { createSelectionQueue } = loadTsModule("src/lib/selection-queue.ts");
const brandCopy = JSON.parse(readSrc("../../shared/brand-copy.json"));
const EN = JSON.parse(readSrc("src/i18n/en.json"));

function t(key, params) {
  const template =
    brandCopy.locales.en[key] ?? EN[key] ?? String(key);
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (raw, name) =>
    params[name] === undefined ? raw : String(params[name]),
  );
}

const composer = loadTsModule("src/components/composer.ts", {
  "../i18n": { t },
  "../lib/format": {
    escapeHtml: (value) =>
      String(value)
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;")
        .replace(/'/g, "&#39;"),
    modelWithEffort: (model) => model,
    workspaceName: (path) => String(path).split(/[\\/]/).pop() ?? "",
  },
  "../state/store": {
    stripEffort: (route) => String(route ?? "").split("#")[0].trim(),
  },
});

// --- Queue strip -------------------------------------------------------------

test("renderQueueMarkup renders a compact single-row chip with clear actions", () => {
  const markup = composer.renderQueueMarkup({
    queuedPrompts: [
      { id: "q1", text: "first queued prompt\nwith a second line", kind: "follow-up" },
      { id: "q2", text: "steer this", kind: "steer" },
    ],
  });

  assert.match(markup, /class="queue-bar"/);
  assert.match(markup, /class="queue-chip queued-prompt"/);
  assert.match(markup, /class="queue-mode queue-kind mode-follow-up"/);
  assert.match(markup, /class="queue-mode queue-kind mode-steer"/);
  assert.match(markup, /class="queue-chip-text queue-text queue-prompt-text"/);
  assert.match(markup, /data-queue-preview="q1"/);
  assert.match(markup, /data-queue-send-now="q1"/);
  assert.match(markup, /data-queue-promote="q1"/);
  assert.match(markup, /data-queue-edit="q1"/);
  assert.match(markup, /data-queue-remove="q1"/);
  assert.match(markup, />Send now</);
  assert.match(markup, />Edit</);
  assert.match(markup, />Cancel</);
  assert.doesNotMatch(markup, />Promote</);
  assert.doesNotMatch(markup, />Remove</);
});

test("renderQueueMarkup accepts legacy string queue entries", () => {
  const markup = composer.renderQueueMarkup({ queuedPrompts: ["plain text"] });
  assert.match(markup, /data-queue-id="0"/);
  assert.match(markup, /data-queue-preview="0"/);
  assert.match(markup, /plain text/);
});

test("queue strip stacks single-line rows vertically in CSS", () => {
  const css = readSrc("src/styles/composer.css");
  const queueBar = /\.queue-bar\s*\{([^}]*)\}/s.exec(css)?.[1] ?? "";
  assert.match(queueBar, /flex-direction:\s*column/);
  assert.match(queueBar, /overflow-y:\s*auto/);
  assert.match(/\.queue-chip\s*\{([^}]*)\}/s.exec(css)?.[1] ?? "", /width:\s*100%/);
});

test("environment parser keeps WSL/SSH URIs and project badges consistent", () => {
  const environments = loadTsModule("src/state/environments.ts", {
    "../i18n": { t: (key, params) => (params ? `${key}:${params.name}` : key) },
  });
  const wsl = environments.parseWorkspaceEnvironment("wsl://fcode-dev/home/user/work/fcode");
  assert.equal(wsl.kind, "wsl");
  assert.equal(wsl.envId, "wsl:fcode-dev");
  assert.equal(wsl.posixPath, "/home/user/work/fcode");
  const unc = environments.parseWorkspaceEnvironment("\\\\wsl.localhost\\fcode-dev\\home\\user");
  assert.equal(unc.envId, "wsl:fcode-dev");
  assert.equal(unc.posixPath, "/home/user");
  const ssh = environments.parseWorkspaceEnvironment("ssh://prod/srv/app");
  assert.equal(ssh.envId, "ssh:prod");
  assert.equal(ssh.posixPath, "/srv/app");
  assert.equal(environments.workspaceEnvironmentId("/home/user/proj"), "local");
  assert.equal(environments.remoteWorkspacePath("wsl:fcode-dev", "fcode-dev", "/home/user", true), "\\\\wsl.localhost\\fcode-dev\\home\\user");
  assert.equal(environments.remoteWorkspacePath("ssh:prod", "prod", "/srv/app", true), "ssh://prod/srv/app");
});

// --- Image attachments -------------------------------------------------------

test("renderAttachmentsMarkup renders a crisp image thumbnail, dimensions and size", () => {
  const markup = composer.renderAttachmentsMarkup({
    attachments: [
      {
        name: "clipboard-640x480.png",
        path: "",
        kind: "image",
        mimeType: "image/png",
        dataBase64: "AAAA",
        width: 640,
        height: 480,
        sizeBytes: 2048,
      },
    ],
  });

  assert.match(markup, /class="attachment-thumb"/);
  assert.match(markup, /src="data:image\/png;base64,AAAA"/);
  assert.match(markup, /clipboard-640x480\.png/);
  assert.match(markup, /640×480/);
  assert.match(markup, />2 KB</);
  assert.match(markup, /data-attachment-remove="0"/);
  assert.match(markup, />×</);
});

test("renderAttachmentsMarkup never fabricates a thumbnail for a plain file path", () => {
  const markup = composer.renderAttachmentsMarkup({
    attachments: [{ name: "main.rs", path: "/repo/src/main.rs", kind: "file" }],
  });
  assert.doesNotMatch(markup, /attachment-thumb/);
  assert.match(markup, /main\.rs/);
});

// --- Store helpers -----------------------------------------------------------

installGlobal("localStorage", createStorage());
const store = loadTsModule("src/state/store.ts", {
  "../../package.json": JSON.parse(readSrc("package.json")),
  "../i18n": { setLocale: () => {}, isLocale: (value) => value === "en" || value === "tr" || value === "fa" },
  "../lib/format": {
    workspaceName: (path) => String(path).split(/[\\/]/).filter(Boolean).pop() ?? "",
  },
  "../lib/themes": { THEME_OPTIONS: [{ id: "dark" }] },
  "./types": {
    isOrchestratorMode: (value) => value === "auto" || value === "manual",
    isPermissionMode: (value) =>
      ["ask", "plan", "auto-edit", "swarm-auto"].includes(value),
    isReasoningEffort: (value) =>
      ["low", "medium", "high", "max", "ultra"].includes(value),
  },
});

test("isEphemeralWorkspacePath rejects platform temp and e2e workspaces", () => {
  for (const path of [
    "C:\\Users\\user\\AppData\\Local\\Temp\\fcode-123",
    "C:\\Temp\\fcode-456",
    "/tmp/fcode-build",
    "/home/user/fcode-e2e-run",
    "C:\\work\\fcode-win-789",
  ]) {
    assert.equal(store.isEphemeralWorkspacePath(path), true, path);
  }
  assert.equal(store.isEphemeralWorkspacePath("/home/user/work/fcode"), false);
  assert.equal(store.isEphemeralWorkspacePath("C:\\work\\real-project"), false);
});

test("rememberWorkspace refuses ephemeral paths", () => {
  store.state.workspaces = [];
  store.rememberWorkspace("/tmp/fcode-scratch");
  store.rememberWorkspace("/home/user/work/real-project");
  assert.deepEqual(
    store.state.workspaces.map((entry) => entry.path),
    ["/home/user/work/real-project"],
  );
});

test("loadWorkspaces prunes legacy temp entries from storage", () => {
  localStorage.setItem(
    "fcode-workspaces",
    JSON.stringify([
      { path: "/tmp/fcode-legacy", name: "fcode-legacy", pinned: false, lastUsed: 1 },
      { path: "/home/user/work/keep", name: "keep", pinned: false, lastUsed: 2 },
    ]),
  );
  const loaded = store.loadWorkspaces();
  assert.deepEqual(loaded.map((entry) => entry.path), ["/home/user/work/keep"]);
  const persisted = JSON.parse(localStorage.getItem("fcode-workspaces"));
  assert.deepEqual(persisted.map((entry) => entry.path), ["/home/user/work/keep"]);
});

// --- Queue actions -----------------------------------------------------------

let promptElement = null;
let nextSessionSnapshot = {};
const apiCalls = [];
const toasts = [];
const systemNotes = [];
const hooks = {
  renderChat: () => {},
  renderSidePanel: () => {},
  renderInspector: () => {},
  renderWorkspaceTabs: () => {},
  applyTheme: () => {},
  applyLocaleToChrome: () => {},
  toast: (message) => toasts.push(message),
  openProviderWizard: () => {},
  openSettingsHub: () => {},
  openAutomationsStudio: () => {},
  showHelp: () => {},
  showManualPath: () => {},
  showSwarmModal: () => {},
  closeModal: () => {},
};

const sessionActions = loadTsModule("src/state/actions-session.ts", {
  "../api/client": {
    apiGet: async (path) => {
      if (path.includes("/events")) return { events: [] };
      if (path.endsWith("/spend")) return {};
      return nextSessionSnapshot;
    },
    apiPost: async (path, body) => {
      apiCalls.push({ path, body });
      return {};
    },
    isTauri: () => false,
    openSseStream: () => () => {},
  },
  "../components/chat": { parseDiff: () => [] },
  "../i18n": { t },
  "../lib/composer-history": { pushPromptHistory: () => {} },
  "../lib/selection-queue": { selectionQueue: createSelectionQueue() },
  "../lib/format": {
    formatId: (value) => String(value),
    humanStatus: (value) => String(value),
    modelWithEffort: (model) => model,
    normalizeVerificationStatus: (value) => {
      const status = String(value ?? "").trim().toLowerCase();
      if (status === "passed" || status === "pass") return "passed";
      if (status === "failed" || status === "fail" || status === "failure") return "failed";
      return "not_checked";
    },
    parseVerificationChecks: (raw) =>
      Array.isArray(raw)
        ? raw.map((item) => {
            const check = item ?? {};
            const exitCode = check.exit_code ?? check.exitCode;
            return {
              name: String(check.name ?? "check"),
              program: String(check.program ?? ""),
              args: Array.isArray(check.args) ? check.args.map(String) : [],
              passed: Boolean(check.passed),
              exitCode: exitCode == null ? null : Number(exitCode),
              durationMs: Number(check.duration_ms ?? check.durationMs ?? 0),
              timedOut: Boolean(check.timed_out ?? check.timedOut),
              output: String(check.output ?? ""),
            };
          })
        : [],
    statusClass: () => "",
    workspaceName: (path) => String(path).split(/[\\/]/).filter(Boolean).pop() ?? "",
  },
  "./store": {
    clearStreamingDeltas: () => {},
    finalizeStreamTurn: () => {},
    provisionalStreamingTurn: () => null,
    streamingBufferTurn: () => null,
    flushStreamingDeltas: () => {},
    queueAssistantDelta: () => {},
    dequeuePrompt: store.dequeuePrompt,
    enqueuePrompt: store.enqueuePrompt,
    removeQueuedPrompt: store.removeQueuedPrompt,
    setBaseModel: store.setBaseModel,
    state: store.state,
  },
  "./actions-context": {
    el: (selector) => (selector === "#prompt" ? promptElement : null),
    hooks,
    pushSystemNote: (text) => systemNotes.push(text),
    syncWindowTitle: () => {},
  },
  "./actions-settings": {
    handleSettingsSlash: async () => false,
    patchSettings: async () => {},
    refreshCatalog: async () => {},
  },
  "./actions-workspace": { handleWorkspaceSlash: async () => false },
  "./actions-vertical": {
    activateVertical: async () => false,
    addSessionNote: async () => false,
    applyVerticalAccent: () => {},
    loadSessionNotes: async () => {},
    loadSessionVertical: async () => {},
    loadVerticalPanels: async () => {},
    loadVerticalSettings: async () => {},
    loadVerticalStatusPills: async () => {},
    runVerticalGuidedAction: async () => false,
    saveVerticalSettings: async () => false,
  },
});

function resetState() {
  apiCalls.length = 0;
  toasts.length = 0;
  systemNotes.length = 0;
  promptElement = null;
  nextSessionSnapshot = {};
  Object.assign(store.state, {
    session: "session-1",
    sessionStatus: "idle",
    pending: false,
    creating: false,
    attachments: [],
    messages: [],
    events: [],
    lastSeq: 0,
    title: "test",
    cwd: "/home/user/work/project",
    verificationStatus: "not_checked",
    verificationChecks: [],
    queuedPrompts: [],
    queuedPrompt: null,
  });
}

test("sendQueuedNow dispatches immediately when the session is idle", async () => {
  resetState();
  store.state.queuedPrompts = [
    { id: "q1", text: "queued text", kind: "follow-up" },
  ];
  await sessionActions.sendQueuedNow("q1");
  const prompts = apiCalls.filter((call) => call.path.endsWith("/prompt"));
  assert.equal(prompts.length, 1);
  assert.equal(prompts[0].path, "/api/v1/sessions/session-1/prompt");
  assert.equal(prompts[0].body.text, "queued text");
  assert.deepEqual(store.state.queuedPrompts, []);
});

test("sendQueuedNow steers and cancels an active turn", async () => {
  resetState();
  store.state.pending = true;
  store.state.queuedPrompts = [
    { id: "a", text: "first", kind: "follow-up" },
    { id: "q2", text: "send me now", kind: "follow-up" },
  ];
  await sessionActions.sendQueuedNow("q2");
  assert.ok(apiCalls.some((call) => call.path.endsWith("/cancel")));
  assert.equal(store.state.queuedPrompts[0].id, "q2");
  assert.equal(store.state.queuedPrompts[0].kind, "steer");
  // A double click after promotion must not cancel/send twice.
  const cancelsBefore = apiCalls.filter((call) => call.path.endsWith("/cancel")).length;
  await sessionActions.sendQueuedNow("q2");
  assert.equal(apiCalls.filter((call) => call.path.endsWith("/cancel")).length, cancelsBefore);
});

test("notice events render as system notes", () => {
  resetState();
  sessionActions.applyEvents([
    {
      seq: 1,
      kind: {
        type: "notice",
        data: { text: "workspace instruction file `AGENTS.md` was truncated" },
      },
    },
  ]);
  assert.deepEqual(systemNotes, [
    "workspace instruction file `AGENTS.md` was truncated",
  ]);
  resetState();
  sessionActions.applyEvents([
    { seq: 1, kind: { type: "notice", data: { text: "   " } } },
  ]);
  assert.deepEqual(systemNotes, [], "blank notices must not render");
});

test("same-model events never add a fake model switched system note", () => {
  resetState();
  sessionActions.applyEvents([
    { seq: 1, kind: { type: "session_started", data: { cwd: "/home/user/project", model: "mock/model#ultra", title: "t" } } },
    { seq: 2, kind: { type: "model_changed", data: { from: "mock/model#ultra", to: "mock/model#ultra" } } },
  ]);
  assert.equal(systemNotes.length, 0);
  sessionActions.applyEvents([
    { seq: 3, kind: { type: "model_changed", data: { from: "mock/model#ultra", to: "mock/other#ultra" } } },
  ]);
  assert.deepEqual(systemNotes, ["model switched · mock/model#ultra → mock/other#ultra"]);
});

test("spend cap failures render localized messages with both amounts", () => {
  resetState();
  const sessionCap =
    "session spend cap reached ($1.2000 >= $1.0000); raise max_session_cost_usd or start a new session";
  const localized = sessionActions.localizeSpendCapError(sessionCap);
  assert.ok(localized, "session cap message must localize");
  assert.match(localized, /\$1\.2000/);
  assert.match(localized, /\$1\.0000/);
  assert.notEqual(localized, sessionCap, "cap status must not stay raw English");
  const turnCap =
    "turn spend cap reached ($0.6000 >= $0.5000); raise max_turn_cost_usd or start a new turn";
  const localizedTurn = sessionActions.localizeSpendCapError(turnCap);
  assert.ok(localizedTurn, "turn cap message must localize");
  assert.match(localizedTurn, /\$0\.6000/);
  assert.equal(
    sessionActions.localizeSpendCapError("provider unavailable"),
    null,
    "unrelated errors keep their original text",
  );

  sessionActions.applyEvents([
    { seq: 1, kind: { type: "error", data: { error: { message: sessionCap } } } },
  ]);
  const last = store.state.messages.at(-1);
  assert.equal(last.role, "error");
  assert.equal(last.text, localized, "journal error events render localized");
});

test("verification_completed updates reducer state and keeps the streamed answer last", () => {
  resetState();
  store.state.messages.push(
    { role: "user", text: "run checks", tools: [] },
    { role: "assistant", text: "partial", tools: [], streaming: true },
  );
  sessionActions.applyEvents([
    {
      seq: 1,
      kind: {
        type: "verification_completed",
        data: {
          turn_id: "t1",
          attempt: 1,
          max_attempts: 2,
          status: "failed",
          checks: [
            {
              name: "tests",
              program: "cargo",
              args: ["test"],
              passed: false,
              exit_code: 101,
              duration_ms: 1250,
              output: "test failed",
            },
          ],
        },
      },
    },
    {
      seq: 2,
      kind: {
        type: "assistant_message",
        data: { turn_id: "t1", text: "final answer", model: "mock/model" },
      },
    },
  ]);
  assert.equal(store.state.verificationStatus, "failed");
  assert.equal(store.state.verificationChecks.length, 1);
  assert.equal(store.state.verificationChecks[0].durationMs, 1250);
  assert.equal(store.state.verificationChecks[0].exitCode, 101);
  assert.equal(store.state.verificationChecks[0].timedOut, false);
  assert.deepEqual(
    store.state.messages.map((message) => message.role),
    ["user", "system", "assistant"],
  );
  const note = store.state.messages[1].text;
  assert.match(note, /Verification · verification failed \(1\/2\)/);
  assert.match(note, /✗ tests · cargo test \(1250 ms\)/);
  assert.match(note, /test failed/);
  const answers = store.state.messages.filter((message) => message.role === "assistant");
  assert.equal(answers.length, 1);
  assert.equal(answers[0].text, "final answer");
  assert.equal(answers[0].streaming, undefined);
});

test("loadSessionSummary ignores verification fields from an older summary", async () => {
  resetState();
  store.state.lastSeq = 11;
  nextSessionSnapshot = {
    summary: {
      id: "session-1",
      last_seq: 10,
      status: "idle",
      verification_status: "passed",
      verification_checks: [
        { name: "tests", program: "cargo", passed: true, duration_ms: 8 },
      ],
    },
  };
  await sessionActions.loadSessionSummary();
  assert.equal(store.state.verificationStatus, "not_checked");
  assert.deepEqual(store.state.verificationChecks, []);
  nextSessionSnapshot = {
    summary: {
      id: "session-1",
      last_seq: 12,
      status: "idle",
      verification_status: "passed",
      verification_checks: [
        { name: "tests", program: "cargo", passed: true, duration_ms: 8 },
      ],
    },
  };
  await sessionActions.loadSessionSummary();
  assert.equal(store.state.verificationStatus, "passed");
  assert.equal(store.state.verificationChecks.length, 1);
  assert.equal(store.state.verificationChecks[0].durationMs, 8);
});

test("loadSessionSummary clears stale verification checks when summary omits the list", async () => {
  resetState();
  store.state.lastSeq = 11;
  store.state.verificationStatus = "failed";
  store.state.verificationChecks = [
    { name: "stale", program: "cargo", args: [], passed: false, durationMs: 9, exitCode: 1, timedOut: false, output: "old" },
  ];
  nextSessionSnapshot = {
    summary: {
      id: "session-1",
      last_seq: 12,
      status: "idle",
      verification_status: "not_checked",
    },
  };
  await sessionActions.loadSessionSummary();
  assert.equal(store.state.verificationStatus, "not_checked");
  assert.deepEqual(store.state.verificationChecks, []);
});

test("addImageAttachment enforces caps, dimensions, mime and duplicates", () => {
  resetState();
  const imageState = loadTsModule("src/components/image-attachments.ts", {
    "../api/client": { isTauri: () => false },
    "../bindings": { commands: {} },
    "../state/store": { state: store.state },
  });
  const valid = { name: "a.png", path: "", kind: "image", mimeType: "image/png", dataBase64: "AAAA", width: 32, height: 24, sizeBytes: 512 };
  assert.equal(imageState.addImageAttachment(valid).ok, true);
  assert.equal(imageState.addImageAttachment(valid).reason, "duplicate");
  assert.equal(imageState.addImageAttachment({ ...valid, name: "bad.svg", mimeType: "image/svg+xml", dataBase64: "BBBB" }).reason, "unreadable");
  assert.equal(imageState.addImageAttachment({ ...valid, name: "big.png", dataBase64: "CCCC", sizeBytes: 9 * 1024 * 1024 }).reason, "too_large");
  assert.equal(imageState.addImageAttachment({ ...valid, name: "huge.png", dataBase64: "DDDD", width: 9000 }).reason, "dimensions");
  for (let index = 0; index < 3; index += 1) {
    assert.equal(imageState.addImageAttachment({ ...valid, name: `extra-${index}.png`, dataBase64: `E${index}E${index}` }).ok, true);
  }
  assert.equal(imageState.addImageAttachment({ ...valid, name: "overflow.png", dataBase64: "FFFF" }).reason, "too_many");
});

test("editQueuedPrompt removes the item and loads its text into #prompt", () => {
  resetState();
  let focused = false;
  let dispatched = "";
  promptElement = {
    value: "",
    style: {},
    focus: () => {
      focused = true;
    },
    dispatchEvent: (event) => {
      dispatched = event.type;
    },
  };
  store.state.queuedPrompts = [
    { id: "q3", text: "edit this prompt", kind: "follow-up" },
  ];
  sessionActions.editQueuedPrompt("q3");
  assert.equal(promptElement.value, "edit this prompt");
  assert.equal(focused, true);
  assert.equal(dispatched, "input");
  assert.deepEqual(store.state.queuedPrompts, []);
});
