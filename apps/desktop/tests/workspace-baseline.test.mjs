// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Verifies workspace baseline wiring: snapshot mapping into state and diff rendering.

import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const desktopRoot = new URL("..", import.meta.url);
const readSrc = (rel) => readFileSync(new URL(rel, desktopRoot), "utf8");
const require = createRequire(new URL("package.json", desktopRoot).href);
const ts = require("typescript");

function loadTsModule(rel, stubs = {}) {
  const source = readSrc(rel);
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext },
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
          .map((part) => {
            const pieces = part.trim().split(/\s+as\s+/);
            if (pieces.length === 2) return `${pieces[0].trim()}: ${pieces[1].trim()}`;
            return part.trim();
          })
          .filter(Boolean)
          .join(", ");
        return `const { ${bound} } = globalThis.__wbStubs[${JSON.stringify(spec)}];`;
      }
      const defaultMatch = /^import\s+([A-Za-z_$][\w$]*)\s+from\s+/.exec(statement.trim());
      if (defaultMatch) {
        return `const ${defaultMatch[1]} = globalThis.__wbStubs[${JSON.stringify(spec)}];`;
      }
      const starMatch = /^import\s+\*\s+as\s+([A-Za-z_$][\w$]*)\s+from\s+/.exec(statement.trim());
      if (starMatch) {
        return `const ${starMatch[1]} = globalThis.__wbStubs[${JSON.stringify(spec)}];`;
      }
      return "";
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const body = `"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`;
  const factory = new Function(body);
  const previous = globalThis.__wbStubs;
  globalThis.__wbStubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__wbStubs = previous;
  }
}

const EN = JSON.parse(readSrc("src/i18n/en.json"));
function t(key, params) {
  const template = EN[key] ?? String(key);
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (raw, name) => (params[name] === undefined ? raw : String(params[name])));
}
const escapeHtml = (value) =>
  String(value)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");

test("diff panel renders unknown/truncated dirty baseline states", () => {
  const diff = loadTsModule("src/components/diff.ts", {
    "../i18n": { t },
    "../lib/format": { escapeHtml },
  });

  const truncated = diff.renderDiffPanel({
    diff: [],
    diffMode: "unified",
    diffPath: null,
    diffFilter: "",
    workspaceBaseline: {
      git: true,
      branch: "main",
      head: "abcdef1234567890",
      dirty_files: Array.from({ length: 256 }, (_, i) => `f${i}.rs`),
      dirty_paths_truncated: true,
      dirty_state_known: true,
    },
  });
  assert.match(truncated, /at least 256 dirty files at start/);

  const unknown = diff.renderDiffPanel({
    diff: [],
    diffMode: "unified",
    diffPath: null,
    diffFilter: "",
    workspaceBaseline: {
      git: true,
      branch: "main",
      head: "abcdef1234567890",
      dirty_files: [],
      dirty_paths_truncated: false,
      dirty_state_known: false,
    },
  });
  assert.match(unknown, /dirty state unknown at start/);
  assert.doesNotMatch(unknown, /clean tree at session start|No dirty files/);
});

test("diff panel renders workspace baseline banner when baseline is present", () => {
  const diff = loadTsModule("src/components/diff.ts", {
    "../i18n": { t },
    "../lib/format": { escapeHtml },
  });

  const html = diff.renderDiffPanel({
    diff: [],
    diffMode: "unified",
    diffPath: null,
    diffFilter: "",
    workspaceBaseline: {
      git: true,
      branch: "main",
      head: "abcdef1234567890",
      dirty_files: ["a.txt", "b.txt"],
    },
  });

  assert.match(html, /data-workspace-baseline="1"/);
  assert.match(html, /Session baseline/);
  assert.match(html, /main/);
  assert.match(html, /abcdef123456/);
  assert.doesNotMatch(html, /abcdef1234567890/);
  assert.match(html, /2 dirty files at start/);
  assert.match(html, /No changes yet/);
});

test("diff panel renders no-git baseline and omits banner when baseline is absent", () => {
  const diff = loadTsModule("src/components/diff.ts", {
    "../i18n": { t },
    "../lib/format": { escapeHtml },
  });

  const noGit = diff.renderDiffPanel({
    diff: [],
    diffMode: "unified",
    diffPath: null,
    diffFilter: "",
    workspaceBaseline: { git: false, dirty_files: [] },
  });
  assert.match(noGit, /No git repository/);

  const none = diff.renderDiffPanel({
    diff: [],
    diffMode: "unified",
    diffPath: null,
    diffFilter: "",
    workspaceBaseline: null,
  });
  assert.doesNotMatch(none, /data-workspace-baseline/);
});

test("loadSessionSummary maps workspace_baseline from snapshot into state", async () => {
  const state = {
    session: "s1",
    selectionEpoch: 1,
    sessionSummary: null,
    workspaceBaseline: null,
    sessionSpend: null,
    sessionStatus: "idle",
    pending: false,
    title: "old",
    model: "",
    cwd: "",
    messages: [],
  };

  const hooks = { renderChat: () => {}, toast: () => {} };
  const apiGet = async (url) => {
    if (url === "/api/v1/sessions/s1") {
      return {
        summary: { id: "s1", title: "t", status: "idle", model: "m", cwd: "/tmp/repo" },
        workspace_baseline: {
          git: true,
          branch: "feat/x",
          head: "1234567890abcdef",
          head_ref: "refs/heads/feat/x",
          dirty_files: ["one.rs"],
        },
      };
    }
    if (url === "/api/v1/sessions/s1/spend") {
      return { input_tokens: 0, output_tokens: 0, cached_input_tokens: 0, estimated_cost_usd: 0 };
    }
    throw new Error(`unexpected url: ${url}`);
  };

  const mod = loadTsModule("src/state/actions-session.ts", {
    "../api/client": { apiGet, apiPost: async () => ({}), apiDelete: async () => ({}), describeError: (e) => ({ message: String(e), code: "" }), openSseStream: () => () => {} },
    "../components/approval": {},
    "../components/chat": { parseDiff: () => [] },
    "../i18n": { t },
    "../lib/composer-history": { pushPromptHistory: () => {} },
    "../lib/format": { formatId: (v) => String(v ?? ""), humanStatus: (v) => String(v ?? ""), modelWithEffort: (m) => m, statusClass: () => "", workspaceName: (p) => String(p).split("/").pop(), type: undefined },
    "../lib/mentions": { parseMentionPaths: () => [] },
    "../lib/selection-queue": { selectionQueue: { runUser: async (_o, fn) => fn({ cancelled: () => false }), runStartup: async (_o, fn) => fn({ cancelled: () => false }), hasUserTask: () => false, noteUserChoice: () => {} } },
    "../lib/session-transcript": { buildTranscriptMarkdown: () => "" },
    "./actions-vertical": { activateVertical: async () => {}, addSessionNote: async () => {}, applyVerticalAccent: () => {}, loadSessionNotes: async () => {}, loadSessionVertical: async () => {}, loadVerticalPanels: async () => {}, loadVerticalSettings: async () => {}, loadVerticalStatusPills: async () => {}, runVerticalGuidedAction: async () => false, saveVerticalSettings: async () => false, loadVerticals: async () => {} },
    "./store": {
      clearStreamingDeltas: () => {},
      dequeuePrompt: () => null,
      enqueuePrompt: () => {},
      finalizeStreamTurn: () => {},
      flushStreamingDeltas: () => {},
      provisionalStreamingTurn: () => null,
      queueAssistantDelta: () => {},
      removeQueuedPrompt: () => {},
      setBaseModel: (m) => { state.model = String(m ?? ""); },
      state,
      streamingBufferTurn: () => null,
    },
    "./actions-context": { el: () => null, hooks, pushSystemNote: () => {}, syncWindowTitle: () => {} },
    "./actions-settings": { handleSettingsSlash: async () => {}, patchSettings: async () => {}, refreshCatalog: async () => {} },
    "./actions-workspace": { handleWorkspaceSlash: async () => {} },
  });

  await mod.loadSessionSummary();

  assert.deepEqual(state.workspaceBaseline, {
    git: true,
    branch: "feat/x",
    head: "1234567890abcdef",
    head_ref: "refs/heads/feat/x",
    dirty_files: ["one.rs"],
    dirty_paths_truncated: false,
    dirty_state_known: true,
  });
  assert.equal(state.title, "t");
  assert.equal(state.cwd, "/tmp/repo");
});

test("diff panel escapes malicious branch names in baseline banner", () => {
  const diff = loadTsModule("src/components/diff.ts", {
    "../i18n": { t },
    "../lib/format": { escapeHtml },
  });

  const html = diff.renderDiffPanel({
    diff: [],
    diffMode: "unified",
    diffPath: null,
    diffFilter: "",
    workspaceBaseline: {
      git: true,
      branch: `feat/<script>alert("x")</script><img onerror=boom src=x>`,
      head: "abcdef1234567890",
      dirty_files: [],
    },
  });

  assert.match(html, /data-workspace-baseline="1"/);
  assert.doesNotMatch(html, /<script>alert\("x"\)<\/script>/);
  assert.doesNotMatch(html, /<img onerror=boom src=x>/);
  assert.match(html, /&lt;script&gt;alert\(&quot;x&quot;\)&lt;\/script&gt;&lt;img onerror=boom src=x&gt;/);
});


test("loadSessionSummary refreshes diff inspector only when baseline changes", async () => {
  const state = {
    session: "s1",
    selectionEpoch: 1,
    sessionSummary: null,
    workspaceBaseline: null,
    sessionSpend: null,
    sessionStatus: "idle",
    pending: false,
    title: "old",
    model: "",
    cwd: "",
    messages: [],
    inspector: "diff",
  };

  let inspectorRenders = 0;
  const hooks = { renderChat: () => {}, renderInspector: () => { inspectorRenders += 1; }, toast: () => {} };
  let baselinePayload = {
    git: true,
    branch: "main",
    head: "abc123",
    head_ref: "refs/heads/main",
    dirty_files: ["a.rs"],
    dirty_paths_truncated: false,
    dirty_state_known: true,
  };

  const apiGet = async (url) => {
    if (url === "/api/v1/sessions/s1") {
      return {
        summary: { id: "s1", title: "t", status: "idle", model: "m", cwd: "/tmp/repo" },
        workspace_baseline: baselinePayload,
      };
    }
    if (url === "/api/v1/sessions/s1/spend") {
      return { input_tokens: 0, output_tokens: 0, cached_input_tokens: 0, estimated_cost_usd: 0 };
    }
    throw new Error(`unexpected url: ${url}`);
  };

  const mod = loadTsModule("src/state/actions-session.ts", {
    "../api/client": { apiGet, apiPost: async () => ({}), apiDelete: async () => ({}), describeError: (e) => ({ message: String(e), code: "" }), openSseStream: () => () => {} },
    "../components/approval": {},
    "../components/chat": { parseDiff: () => [] },
    "../i18n": { t },
    "../lib/composer-history": { pushPromptHistory: () => {} },
    "../lib/format": { formatId: (v) => String(v ?? ""), humanStatus: (v) => String(v ?? ""), modelWithEffort: (m) => m, statusClass: () => "", workspaceName: (p) => String(p).split("/").pop(), type: undefined },
    "../lib/mentions": { parseMentionPaths: () => [] },
    "../lib/selection-queue": { selectionQueue: { runUser: async (_o, fn) => fn({ cancelled: () => false }), runStartup: async (_o, fn) => fn({ cancelled: () => false }), hasUserTask: () => false, noteUserChoice: () => {} } },
    "../lib/session-transcript": { buildTranscriptMarkdown: () => "" },
    "./actions-vertical": { activateVertical: async () => {}, addSessionNote: async () => {}, applyVerticalAccent: () => {}, loadSessionNotes: async () => {}, loadSessionVertical: async () => {}, loadVerticalPanels: async () => {}, loadVerticalSettings: async () => {}, loadVerticalStatusPills: async () => {}, runVerticalGuidedAction: async () => false, saveVerticalSettings: async () => false, loadVerticals: async () => {} },
    "./store": {
      clearStreamingDeltas: () => {},
      dequeuePrompt: () => null,
      enqueuePrompt: () => {},
      finalizeStreamTurn: () => {},
      flushStreamingDeltas: () => {},
      provisionalStreamingTurn: () => null,
      queueAssistantDelta: () => {},
      removeQueuedPrompt: () => {},
      setBaseModel: (m) => { state.model = String(m ?? ""); },
      state,
      streamingBufferTurn: () => null,
    },
    "./actions-context": { el: () => null, hooks, pushSystemNote: () => {}, syncWindowTitle: () => {} },
    "./actions-settings": { handleSettingsSlash: async () => {}, patchSettings: async () => {}, refreshCatalog: async () => {} },
    "./actions-workspace": { handleWorkspaceSlash: async () => {} },
  });

  await mod.loadSessionSummary();
  assert.equal(inspectorRenders, 1);

  await mod.loadSessionSummary();
  assert.equal(inspectorRenders, 1, "unchanged baseline must not rerender diff inspector");

  baselinePayload = { ...baselinePayload, dirty_files: ["a.rs", "b.rs"] };
  await mod.loadSessionSummary();
  assert.equal(inspectorRenders, 2);
});
