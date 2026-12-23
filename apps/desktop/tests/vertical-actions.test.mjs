// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Behavioural tests for vertical panel actions: mode slash commands and
// declared plugin commands with extra arguments share one dispatch entry point.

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
  const transformed = outputText
    .replace(/import\s[^;\n]*?from\s+["']([^"']+)["'];?/g, (statement, spec) => {
      if (!(spec in stubs)) return "";
      const names = /\{([^}]+)\}/.exec(statement)?.[1] ?? "";
      const bound = names
        .split(",")
        .map((part) => part.trim().split(/\s+as\s+/).pop()?.trim())
        .filter(Boolean)
        .join(", ");
      return `const { ${bound} } = globalThis.__verticalTestStubs[${JSON.stringify(spec)}];`;
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const body = `"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`;
  const factory = new Function(body);
  const previous = globalThis.__verticalTestStubs;
  globalThis.__verticalTestStubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__verticalTestStubs = previous;
  }
}

function makeStorage() {
  const values = new Map();
  return {
    getItem: (key) => (values.has(key) ? values.get(key) : null),
    setItem: (key, value) => values.set(key, String(value)),
    removeItem: (key) => values.delete(key),
  };
}

function createHarness() {
  const calls = [];
  const toasts = [];
  const pack = {
    id: "fmath",
    display_name: "fMath",
    accent_hex: "#E5484D",
    modes: [
      { id: "prove", slash_command: "/prove", label: "Prove", permission_profile: "plan" },
      { id: "math", slash_command: "/math", label: "Math", permission_profile: "plan" },
    ],
    panels: [],
  };
  const state = {
    session: "session-1",
    cwd: "/workspace/project",
    activeVertical: null,
    activeVerticalMode: null,
    verticalPacks: [pack],
    verticalPanelData: {},
    messages: [],
    permissionMode: "ask",
  };
  globalThis.localStorage = makeStorage();
  globalThis.document = {
    documentElement: {
      style: {
        setProperty: () => {},
        removeProperty: () => {},
      },
    },
  };
  const api = loadTsModule("src/state/actions-vertical.ts", {
    "../api/client": {
      apiGet: async () => ({}),
      apiPost: async (path, body) => {
        calls.push({ path, body });
        if (path.endsWith("/vertical")) {
          const mode = pack.modes.find((item) => item.slash_command === body.slash_command) ?? null;
          return { vertical: pack, mode, permission_mode: "plan" };
        }
        return {
          ok: true,
          command: String(body.command).startsWith("/") ? body.command : `/${body.command}`,
          plugin: "fmath",
          output: "exported",
        };
      },
      apiDelete: async () => ({}),
    },
    "../i18n": { t: (key) => key },
    "./types": { PERMISSION_MODES: ["ask", "plan", "auto-edit", "swarm-auto"] },
    "./store": { resolvedTheme: () => "dark", state },
    "./actions-context": {
      hooks: {
        toast: (text) => toasts.push(text),
        renderChat: () => {},
        renderInspector: () => {},
      },
    },
  });
  return { api, state, calls, toasts };
}

test("vertical panel mode slash commands activate the matching vertical mode", async () => {
  const { api, state, calls } = createHarness();
  await api.runVerticalPanelAction("/prove", []);
  await api.runVerticalPanelAction("math", []);
  assert.equal(calls.length, 2);
  assert.equal(calls[0].path, "/api/v1/sessions/session-1/vertical");
  assert.deepEqual(calls[0].body, { slash_command: "/prove" });
  assert.deepEqual(calls[1].body, { slash_command: "/math" });
  assert.equal(state.activeVerticalMode.id, "math");
});

test("vertical panel plugin commands forward extra args unchanged", async () => {
  const { api, state, calls } = createHarness();
  await api.runVerticalPanelAction("math-export", ["--format", "markdown"]);
  await api.runVerticalPanelAction("export-md", ["--output", "out.md"]);
  assert.equal(calls.length, 2);
  assert.equal(calls[0].path, "/api/v1/commands/run");
  assert.deepEqual(calls[0].body, {
    command: "math-export",
    args: ["--format", "markdown"],
    cwd: "/workspace/project",
  });
  assert.deepEqual(calls[1].body, {
    command: "export-md",
    args: ["--output", "out.md"],
    cwd: "/workspace/project",
  });
  assert.equal(state.messages.length, 2);
  assert.match(state.messages[0].text, /\/math-export · fmath\nexported/);
});
