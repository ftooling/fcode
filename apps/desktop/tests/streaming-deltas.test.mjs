// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Live streaming delta coalescing: many assistant deltas must produce only a
// small number of DOM renders. TypeScript sources are transpiled in memory
// with the project's own TypeScript package.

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

function createStorage() {
  const values = new Map();
  return {
    getItem: (key) => (values.has(key) ? values.get(key) : null),
    setItem: (key, value) => values.set(key, String(value)),
    removeItem: (key) => values.delete(key),
    clear: () => values.clear(),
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
        return `const { ${bound} } = globalThis.__streamTestStubs[${JSON.stringify(spec)}];`;
      }
      const defaultMatch = /^import\s+([A-Za-z_$][\w$]*)\s+from\s+/.exec(statement.trim());
      if (defaultMatch) {
        return `const ${defaultMatch[1]} = globalThis.__streamTestStubs[${JSON.stringify(spec)}];`;
      }
      return "";
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const body = `"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`;
  const factory = new Function(body);
  const previous = globalThis.__streamTestStubs;
  globalThis.__streamTestStubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__streamTestStubs = previous;
  }
}

const previousLocalStorage = globalThis.localStorage;
installGlobal("localStorage", createStorage());
let store;
try {
  store = loadTsModule("src/state/store.ts", {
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
} finally {
  installGlobal("localStorage", previousLocalStorage);
}

test("N queued deltas coalesce into a single animation-frame render", () => {
  const frames = [];
  const previousRaf = globalThis.requestAnimationFrame;
  const previousCancel = globalThis.cancelAnimationFrame;
  installGlobal("requestAnimationFrame", (callback) => {
    frames.push(callback);
    return frames.length;
  });
  installGlobal("cancelAnimationFrame", () => {});
  try {
    store.state.session = "session-stream";
    store.state.messages = [];
    store.clearStreamingDeltas();
    let renders = 0;
    store.setStreamingRenderCallback(() => {
      renders += 1;
    });

    const deltaCount = 500;
    for (let index = 0; index < deltaCount; index += 1) {
      store.queueAssistantDelta(
        "session-stream",
        "x",
        index % 10 === 0 ? "r" : "",
      );
    }

    assert.equal(renders, 0, "no synchronous render per delta");
    assert.equal(frames.length, 1, "delta burst schedules one frame");
    assert.equal(store.state.messages.length, 0, "state stays untouched before flush");

    while (frames.length > 0) frames.shift()(0);

    assert.equal(renders, 1, "the whole burst renders once");
    assert.equal(store.state.messages.length, 1);
    assert.equal(store.state.messages[0].role, "assistant");
    assert.equal(store.state.messages[0].streaming, true);
    assert.equal(store.state.messages[0].text.length, deltaCount);
    assert.equal(store.state.messages[0].reasoning.length, deltaCount / 10);
  } finally {
    store.setStreamingRenderCallback(null);
    store.clearStreamingDeltas();
    installGlobal("requestAnimationFrame", previousRaf);
    installGlobal("cancelAnimationFrame", previousCancel);
  }
});

test("timer fallback also coalesces a delta burst into one render", async () => {
  const previousRaf = globalThis.requestAnimationFrame;
  installGlobal("requestAnimationFrame", undefined);
  try {
    store.state.session = "session-timer";
    store.state.messages = [];
    store.clearStreamingDeltas();
    let renders = 0;
    store.setStreamingRenderCallback(() => {
      renders += 1;
    });

    for (let index = 0; index < 120; index += 1) {
      store.queueAssistantDelta("session-timer", "chunk");
    }
    assert.equal(renders, 0, "timer path defers rendering");
    await new Promise((resolve) => setTimeout(resolve, store.STREAM_RENDER_DELAY_MS + 40));

    assert.equal(renders, 1, "120 deltas flush in one render");
    assert.equal(store.state.messages[0].text.length, 120 * "chunk".length);
  } finally {
    store.setStreamingRenderCallback(null);
    store.clearStreamingDeltas();
    installGlobal("requestAnimationFrame", previousRaf);
  }
});

test("deltas of different turns never merge into one provisional bubble", () => {
  const frames = [];
  const previousRaf = globalThis.requestAnimationFrame;
  const previousCancel = globalThis.cancelAnimationFrame;
  installGlobal("requestAnimationFrame", (callback) => {
    frames.push(callback);
    return frames.length;
  });
  installGlobal("cancelAnimationFrame", () => {});
  try {
    store.state.session = "session-turns";
    store.state.messages = [];
    store.clearStreamingDeltas();
    store.setStreamingRenderCallback(() => {});

    store.queueAssistantDelta("session-turns", "First answer", "", "turn-a");
    while (frames.length > 0) frames.shift()(0);
    store.queueAssistantDelta("session-turns", "Second answer", "", "turn-b");
    while (frames.length > 0) frames.shift()(0);

    assert.equal(store.state.messages.length, 2, "each turn gets its own bubble");
    assert.equal(store.state.messages[0].text, "First answer");
    assert.equal(store.state.messages[1].text, "Second answer");
  } finally {
    store.setStreamingRenderCallback(null);
    store.clearStreamingDeltas();
    installGlobal("requestAnimationFrame", previousRaf);
    installGlobal("cancelAnimationFrame", previousCancel);
  }
});

test("a delta for a finalized turn is rejected at the buffer", () => {
  const frames = [];
  const previousRaf = globalThis.requestAnimationFrame;
  installGlobal("requestAnimationFrame", (callback) => {
    frames.push(callback);
    return frames.length;
  });
  installGlobal("cancelAnimationFrame", () => {});
  try {
    store.state.session = "session-final";
    store.state.messages = [];
    store.clearStreamingDeltas();
    store.setStreamingRenderCallback(() => {});

    store.finalizeStreamTurn("turn-done");
    assert.equal(store.isFinalizedTurn("turn-done"), true);
    store.queueAssistantDelta("session-final", "stale text", "", "turn-done");
    while (frames.length > 0) frames.shift()(0);
    assert.equal(store.state.messages.length, 0, "stale-turn delta must not create a bubble");

    store.queueAssistantDelta("session-final", "live text", "", "turn-new");
    while (frames.length > 0) frames.shift()(0);
    assert.equal(store.state.messages.length, 1);
    assert.equal(store.state.messages[0].text, "live text");
  } finally {
    store.setStreamingRenderCallback(null);
    store.clearStreamingDeltas();
    installGlobal("requestAnimationFrame", previousRaf);
    installGlobal("cancelAnimationFrame", (callback) => callback);
  }
});
