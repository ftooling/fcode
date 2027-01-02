// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Session-control checks: tree markup, handlers, and dictionary keys must stay
// consistent with each other.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const read = (rel) => readFileSync(new URL(rel, import.meta.url), "utf8");
const desktopRoot = new URL("..", import.meta.url);
const require = createRequire(new URL("package.json", desktopRoot).href);
const ts = require("typescript");
const tree = read("../src/components/project-tree.ts");
const shellEvents = read("../src/components/shell-events.ts");
const modals = read("../src/components/modals.ts");
const actions = read("../src/state/actions-session.ts");
const menus = read("../src/components/context-menus.ts");
const en = JSON.parse(read("../src/i18n/en.json"));
const tr = JSON.parse(read("../src/i18n/tr.json"));

test("session rows expose rename and menu controls", () => {
  assert.match(tree, /data-session-rename/);
  assert.match(tree, /data-session-menu/);
  assert.match(tree, /data-session-node/);
});

test("tree handlers open the rename dialog and the session menu", () => {
  assert.match(shellEvents, /openRenameSessionDialog\(/);
  assert.match(shellEvents, /openSessionContextMenu\(/);
});

test("session menu deletes through the session action", () => {
  assert.match(menus, /deleteSession/);
  assert.match(menus, /session\.deleteConfirmTitle/);
  assert.match(menus, /session\.deleteConfirmMessage/);
});

test("rename modal and session actions exist", () => {
  assert.match(modals, /showRenameSessionModal/);
  assert.match(actions, /export async function renameSession/);
  assert.match(actions, /export async function deleteSession/);
});

test("session control keys exist in both locales", () => {
  for (const key of ["session.rename", "session.delete", "session.deleteConfirmTitle", "session.deleteConfirmMessage", "session.deleted", "session.menu"]) {
    assert.ok(en[key]?.trim(), `en missing ${key}`);
    assert.ok(tr[key]?.trim(), `tr missing ${key}`);
  }
});

test("skill tool calls keep the skill name target and summary copy", () => {
  assert.match(actions, /args\.name/);
  assert.ok(en["chat.loadedSkillsSummary"]?.trim(), "en missing chat.loadedSkillsSummary");
  assert.ok(tr["chat.loadedSkillsSummary"]?.trim(), "tr missing chat.loadedSkillsSummary");
});

function loadTsModule(rel, stubs = {}) {
  const source = readFileSync(new URL(rel, desktopRoot), "utf8");
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.ESNext,
    },
    fileName: rel,
  });
  const exportNames = new Set();
  for (const match of outputText.matchAll(/export\s+(?:async\s+)?(?:function|const|let|var|class)\s+([A-Za-z_$][\w$]*)/g)) {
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
        return `const { ${bound} } = globalThis.__sessionTestStubs[${JSON.stringify(spec)}];`;
      }
      const defaultMatch = /^import\s+([A-Za-z_$][\w$]*)\s+from\s+/.exec(statement.trim());
      if (defaultMatch) {
        return `const ${defaultMatch[1]} = globalThis.__sessionTestStubs[${JSON.stringify(spec)}];`;
      }
      return "";
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const factory = new Function(`"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`);
  const previous = globalThis.__sessionTestStubs;
  globalThis.__sessionTestStubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__sessionTestStubs = previous;
  }
}

function createActionsHarness() {
  const previousStorage = globalThis.localStorage;
  globalThis.localStorage = {
    getItem: () => null,
    setItem: () => {},
    removeItem: () => {},
    clear: () => {},
  };
  const desktopRoot = new URL("..", import.meta.url);
  let store;
  try {
    store = loadTsModule("src/state/store.ts", {
      "../../package.json": JSON.parse(readFileSync(new URL("package.json", desktopRoot), "utf8")),
      "../i18n": { setLocale: () => {}, isLocale: (value) => value === "en" || value === "tr" || value === "fa" },
      "../lib/format": { workspaceName: (path) => String(path).split(/[\\/]/).filter(Boolean).pop() ?? "" },
      "../lib/themes": { THEME_OPTIONS: [{ id: "dark" }] },
      "./types": {
        isOrchestratorMode: (value) => value === "auto" || value === "manual",
        isPermissionMode: (value) => ["ask", "plan", "auto-edit", "swarm-auto"].includes(value),
        isReasoningEffort: (value) => ["low", "medium", "high", "max", "ultra"].includes(value),
      },
    });
  } finally {
    globalThis.localStorage = previousStorage;
  }
  const state = store.state;
  Object.assign(state, {
    session: "s1",
    sessionSummary: null,
    sessionStatus: "active",
    selectionEpoch: 1,
    pending: true,
    creating: false,
    messages: [],
    events: [],
    lastSeq: 0,
    title: "test",
    cwd: "/tmp/project",
    queuedPrompts: [],
    queuedPrompt: null,
    diff: [],
    diffCall: null,
    diffPath: null,
    approval: null,
    approvalInspect: false,
  });
  store.clearStreamingDeltas();
  const hooks = {
    renderChat: () => {},
    renderInspector: () => {},
    renderSidePanel: () => {},
    renderWorkspaceTabs: () => {},
    toast: () => {},
    showShellView: () => {},
    setInspector: () => {},
  };
  store.setStreamingRenderCallback(hooks.renderChat);
  const stubs = {
    "../api/client": {
      apiGet: async () => ({ events: [] }),
      apiPost: async () => ({}),
      apiDelete: async () => ({}),
      describeError: (error) => ({
        message: String(error?.message ?? error),
        details: JSON.stringify(error ?? {}),
        code: String(error?.code ?? ""),
      }),
      isTauri: () => false,
      openSseStream: () => () => {},
    },
    "../components/chat": { parseDiff: () => [] },
    "../i18n": { t: (key) => key },
    "../lib/format": {
      formatId: (value) => String(value),
      humanStatus: (value) => String(value),
      modelWithEffort: (model) => model,
      statusClass: () => "",
      workspaceName: (path) => String(path).split("/").filter(Boolean).pop() ?? "",
    },
    "../lib/mentions": { parseMentionPaths: () => [] },
    "../lib/composer-history": { pushPromptHistory: () => {} },
    "../lib/selection-queue": { selectionQueue: { enqueue: () => {}, dequeue: () => null, remove: () => {} } },
    "../lib/session-transcript": { buildTranscriptMarkdown: () => "" },
    "./actions-vertical": {
      activateVertical: async () => false,
      addSessionNote: async () => false,
      applyVerticalAccent: () => {},
      loadSessionNotes: async () => {},
      loadSessionVertical: async () => {},
      loadVerticalPanels: async () => {},
      loadVerticals: async () => {},
    },
    "./store": store,
    "./actions-context": {
      el: () => null,
      hooks,
      pushSystemNote: (text) => state.messages.push({ role: "system", text, tools: [] }),
      syncWindowTitle: () => {},
    },
    "./actions-settings": {
      handleSettingsSlash: async () => false,
      patchSettings: async () => {},
      refreshCatalog: async () => {},
    },
    "./actions-workspace": { handleWorkspaceSlash: async () => false },
  };
  const actions = loadTsModule("src/state/actions-session.ts", stubs);
  return {
    actions,
    state,
    store,
    cleanup: () => store.setStreamingRenderCallback(null),
  };
}

test("provider retry keeps the streaming assistant bubble last and the final message settles it", () => {
  const harness = createActionsHarness();
  try {
    const { actions, state, store } = harness;
    actions.applyStreamDelta({ session_id: "s1", turn_id: "t1", text: "partial", reasoning: null });
    store.flushStreamingDeltas();
    actions.applyEvents([
      {
        seq: 1,
        kind: {
          type: "tool_call_requested",
          data: { call_id: "call-1", tool: "read_file", arguments: { path: "README.md" } },
        },
      },
    ]);
    actions.applyEvents([
      {
        seq: 2,
        kind: {
          type: "provider_retry",
          data: { turn_id: "t1", attempt: 2, max_attempts: 3, delay_ms: 1000, reason: "rate limited (HTTP 429)" },
        },
      },
    ]);
    const streamingIndex = state.messages.findIndex((message) => message.role === "assistant" && message.streaming);
    assert.ok(streamingIndex >= 0, "the provisional assistant bubble stays open");
    assert.equal(streamingIndex, state.messages.length - 1, "retry note must not separate the bubble from its final");
    assert.ok(state.messages.some((message) => message.role === "system" && message.text.startsWith("retrying in 1.0s")));

    actions.applyStreamDelta({ session_id: "s1", turn_id: "t1", text: " more", reasoning: null });
    store.flushStreamingDeltas();
    assert.equal(
      state.messages.filter((message) => message.role === "assistant").length,
      1,
      "the retried delta extends the same provisional bubble",
    );
    actions.applyEvents([
      {
        seq: 3,
        kind: {
          type: "assistant_message",
          data: { turn_id: "t1", text: "partial more final", model: "mock/model" },
        },
      },
    ]);
    const assistants = state.messages.filter((message) => message.role === "assistant");
    assert.equal(assistants.length, 1, "no partial bubble is stranded");
    assert.equal(assistants[0].text, "partial more final");
    assert.equal(assistants[0].tools.length, 1, "tool rows survive the final settlement");
    assert.ok(!assistants.some((message) => message.streaming), "streaming marker is cleared");
  } finally {
    harness.cleanup();
  }
});
