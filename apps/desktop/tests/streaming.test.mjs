// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Behavioural tests for desktop token streaming: named SSE events, the Tauri
// channel bridge, batched provisional assistant updates, and final/error/cancel
// reconciliation.

import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const desktopRoot = new URL("..", import.meta.url);
const readSrc = (rel) => readFileSync(new URL(rel, desktopRoot), "utf8");
const require = createRequire(new URL("package.json", desktopRoot).href);
const ts = require("typescript");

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
      const named = /\{([^}]+)\}/.exec(statement);
      if (named) {
        const bound = named[1]
          .split(",")
          .map((part) => part.trim().split(/\s+as\s+/).pop()?.trim())
          .filter(Boolean)
          .join(", ");
        return `const { ${bound} } = globalThis.__streamingTestStubs[${JSON.stringify(spec)}];`;
      }
      const defaultMatch = /^import\s+([A-Za-z_$][\w$]*)\s+from\s+/.exec(statement.trim());
      if (defaultMatch) {
        return `const ${defaultMatch[1]} = globalThis.__streamingTestStubs[${JSON.stringify(spec)}];`;
      }
      return "";
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const body = `"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`;
  const factory = new Function(body);
  const previous = globalThis.__streamingTestStubs;
  globalThis.__streamingTestStubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__streamingTestStubs = previous;
  }
}

const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const { createSelectionQueue } = loadTsModule("src/lib/selection-queue.ts");

test("openSseStream registers daemon named events and forwards parsed payloads", () => {
  const instances = [];
  class FakeEventSource {
    constructor(url) {
      this.url = url;
      this.listeners = new Map();
      this.onmessage = null;
      this.onerror = null;
      this.closed = false;
      instances.push(this);
    }
    addEventListener(name, handler) {
      if (!this.listeners.has(name)) this.listeners.set(name, []);
      this.listeners.get(name).push(handler);
    }
    emit(name, data) {
      if (name === "message") {
        this.onmessage?.({ data });
        return;
      }
      for (const handler of this.listeners.get(name) ?? []) handler({ data });
    }
    close() {
      this.closed = true;
    }
  }
  const previousWindow = globalThis.window;
  const previousEventSource = globalThis.EventSource;
  globalThis.window = { location: { search: "" } };
  globalThis.EventSource = FakeEventSource;
  try {
    const client = loadTsModule("src/api/client.ts", {
      "../bindings": { commands: {} },
      "@tauri-apps/api/core": { Channel: class {} },
    });
    const received = [];
    let errors = 0;
    const close = client.openSseStream(
      "/api/v1/sessions/s1/stream",
      (payload) => received.push(payload),
      () => {
        errors += 1;
      },
    );
    assert.equal(instances.length, 1);
    const source = instances[0];
    assert.equal(source.url, "http://127.0.0.1:8899/api/v1/sessions/s1/stream");
    for (const name of ["delta", "session", "lag", "error"]) {
      assert.ok(source.listeners.has(name), `missing SSE listener for ${name}`);
    }

    source.emit("delta", JSON.stringify({ session_id: "s1", text: "Hel" }));
    source.emit("session", JSON.stringify({ seq: 1, kind: { type: "assistant_message" } }));
    source.emit("lag", JSON.stringify({ skipped: 2 }));
    source.emit("error", JSON.stringify({ code: "replay_gap", message: "gap" }));
    source.emit("delta", "{not json");
    source.emit("delta", "");
    source.onerror();

    assert.deepEqual(received, [
      { session_id: "s1", text: "Hel" },
      { seq: 1, kind: { type: "assistant_message" } },
      { skipped: 2 },
      { code: "replay_gap", message: "gap" },
    ]);
    assert.equal(errors, 1);
    close();
    assert.equal(source.closed, true);
  } finally {
    globalThis.window = previousWindow;
    globalThis.EventSource = previousEventSource;
  }
});

test("openSseStream uses the typed Tauri channel bridge inside the desktop shell", () => {
  const calls = [];
  const channels = [];
  class FakeChannel {
    constructor() {
      this.onmessage = () => {};
      channels.push(this);
    }
  }
  const previousWindow = globalThis.window;
  globalThis.window = {
    __TAURI_INTERNALS__: {},
    location: { search: "" },
  };
  try {
    const client = loadTsModule("src/api/client.ts", {
      "../bindings": {
        commands: {
          daemonStream: (path, streamId, channel) => {
            calls.push({ kind: "start", path, streamId, channel });
            return Promise.resolve({ status: "ok", data: null });
          },
          daemonStreamStop: (streamId) => {
            calls.push({ kind: "stop", streamId });
            return Promise.resolve({ status: "ok", data: null });
          },
        },
      },
      "@tauri-apps/api/core": { Channel: FakeChannel },
    });
    const received = [];
    const close = client.openSseStream("/api/v1/sessions/s1/stream", (payload) =>
      received.push(payload),
    );
    assert.equal(calls.length, 1);
    assert.equal(calls[0].kind, "start");
    assert.equal(calls[0].path, "/api/v1/sessions/s1/stream");
    assert.equal(channels.length, 1);
    channels[0].onmessage({ event: "delta", data: JSON.stringify({ session_id: "s1", text: "Hi" }) });
    channels[0].onmessage({ event: "delta", data: "skip" });
    assert.deepEqual(received, [{ session_id: "s1", text: "Hi" }]);

    close();
    assert.equal(calls.length, 2);
    assert.equal(calls[1].kind, "stop");
    assert.equal(calls[1].streamId, calls[0].streamId);
    // Late channel messages after cleanup are ignored.
    channels[0].onmessage({ event: "delta", data: JSON.stringify({ text: "late" }) });
    assert.equal(received.length, 1);
  } finally {
    globalThis.window = previousWindow;
  }
});

function createActionsHarness(apiPost = async () => ({})) {
  const previousLocalStorage = globalThis.localStorage;
  globalThis.localStorage = createStorage();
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
    globalThis.localStorage = previousLocalStorage;
  }
  const state = store.state;
  Object.assign(state, {
    session: "s1",
    sessionSummary: null,
    sessionStatus: "idle",
    selectionEpoch: 1,
    pending: false,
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
  let streamCallback = null;
  let closeCount = 0;
  let renderChatCount = 0;
  const hooks = {
    renderChat: () => {
      renderChatCount += 1;
    },
    renderInspector: () => {},
    renderSidePanel: () => {},
    renderWorkspaceTabs: () => {},
    toast: () => {},
    showShellView: () => {},
    setInspector: () => {},
  };
  // Mirror main.ts: store flushes trigger the shell's chat render.
  store.setStreamingRenderCallback(hooks.renderChat);
  const stubs = {
    "../api/client": {
      apiGet: async () => ({ events: [] }),
      apiPost,
      apiDelete: async () => ({}),
      describeError: (error) => ({
        message: String(error?.message ?? error),
        details: JSON.stringify(error ?? {}),
        code: String(error?.code ?? ""),
      }),
      openSseStream: (path, onEvent) => {
        streamCallback = onEvent;
        return () => {
          closeCount += 1;
        };
      },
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
    "../lib/selection-queue": { selectionQueue: createSelectionQueue() },
    "../lib/session-transcript": { buildTranscriptMarkdown: () => "" },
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
    emit: (payload) => streamCallback?.(payload),
    renders: () => renderChatCount,
    resetRenders: () => {
      renderChatCount = 0;
    },
    closes: () => closeCount,
    cleanup: () => store.setStreamingRenderCallback(null),
  };
}

test("assistant deltas batch into one provisional bubble and final message replaces it", async () => {
  const harness = createActionsHarness();
  try {
    harness.actions.attachSessionStream("s1");
    harness.resetRenders();

    harness.emit({ session_id: "s1", turn_id: "t1", text: "Hel", reasoning: "thin" });
    harness.emit({ session_id: "s1", turn_id: "t1", text: "lo", reasoning: "k " });
    harness.emit({ session_id: "s1", turn_id: "t1", text: "!", reasoning: null });
    assert.equal(harness.state.messages.length, 0, "deltas are not rendered per token");
    assert.equal(harness.renders(), 0, "no render before the coalesced flush");
    await delay(70);

    assert.equal(harness.renders(), 1, "three deltas must coalesce into one render");
    assert.equal(harness.state.messages.length, 1);
    assert.equal(harness.state.messages[0].role, "assistant");
    assert.equal(harness.state.messages[0].text, "Hello!");
    assert.equal(harness.state.messages[0].reasoning, "think ");
    assert.equal(harness.state.messages[0].streaming, true);

    // A second burst appends to the same provisional bubble.
    harness.emit({ session_id: "s1", turn_id: "t1", text: " more", reasoning: null });
    await delay(70);
    assert.equal(harness.state.messages.length, 1);
    assert.equal(harness.state.messages[0].text, "Hello! more");
    assert.equal(harness.renders(), 2);

    // Pending deltas must be discarded when the durable final message arrives.
    harness.emit({ session_id: "s1", turn_id: "t1", text: " stale", reasoning: null });
    harness.emit({
      seq: 1,
      session_id: "s1",
      kind: {
        type: "assistant_message",
        data: { text: "Hello! more", reasoning: "think ", model: "mock/model" },
      },
    });
    await delay(70);
    assert.equal(harness.state.messages.length, 1, "final message replaces provisional bubble");
    assert.equal(harness.state.messages[0].text, "Hello! more");
    assert.equal(harness.state.messages[0].model, "mock/model");
    assert.equal(harness.state.messages[0].streaming, undefined);
    assert.equal(harness.state.lastSeq, 1);
  } finally {
    harness.cleanup();
  }
});

test("error and cancel events clear the provisional streaming bubble and pending buffer", async () => {
  const harness = createActionsHarness();
  try {
    harness.actions.attachSessionStream("s1");

    harness.emit({ session_id: "s1", turn_id: "t1", text: "partial", reasoning: null });
    await delay(70);
    assert.equal(harness.state.messages.length, 1);
    assert.equal(harness.state.messages[0].streaming, true);

    harness.emit({
      seq: 1,
      session_id: "s1",
      kind: { type: "error", data: { error: { message: "backend exploded", code: "backend" } } },
    });
    assert.equal(harness.state.messages.length, 1);
    assert.equal(harness.state.messages[0].role, "error");
    assert.equal(harness.state.messages[0].text, "backend exploded");

    harness.state.messages = [];
    harness.emit({ session_id: "s1", turn_id: "t2", text: "more partial", reasoning: null });
    await delay(70);
    assert.equal(harness.state.messages.length, 1);
    assert.equal(harness.state.messages[0].streaming, true);

    // Cancel with an unflushed delta pending: both bubble and buffer must drop.
    harness.emit({ session_id: "s1", turn_id: "t2", text: " late", reasoning: null });
    harness.emit({
      seq: 2,
      session_id: "s1",
      kind: { type: "turn_cancelled", data: { reason: "user" } },
    });
    await delay(70);
    assert.equal(harness.state.messages.length, 1);
    assert.equal(harness.state.messages[0].role, "system");
    assert.ok(!harness.state.messages.some((message) => message.streaming));
  } finally {
    harness.cleanup();
  }
});

test("deltas from other sessions are ignored and reattaching closes the stream", async () => {
  const harness = createActionsHarness();
  try {
    harness.actions.attachSessionStream("s1");
    harness.resetRenders();
    harness.emit({ session_id: "other", turn_id: "t1", text: "wrong session", reasoning: null });
    harness.emit({ session_id: "s1", turn_id: "t1", text: "", reasoning: null });
    harness.emit({ session_id: "s1", turn_id: "t1", text: "", reasoning: "reasoning only" });
    await delay(70);
    assert.equal(harness.state.messages.length, 1, "reasoning-only delta still streams");
    assert.equal(harness.state.messages[0].text, "");
    assert.equal(harness.renders(), 1);

    harness.actions.attachSessionStream("s1");
    assert.equal(harness.closes(), 1);
  } finally {
    harness.cleanup();
  }
});

test("tauri bridge reconnects after end-of-stream and dispose stops reconnecting", async () => {
  const started = [];
  const stopped = [];
  let release = null;
  class FakeChannel {
    constructor() {
      this.onmessage = () => {};
    }
  }
  const previousWindow = globalThis.window;
  globalThis.window = {
    __TAURI_INTERNALS__: {},
    location: { search: "" },
  };
  try {
    const client = loadTsModule("src/api/client.ts", {
      "../bindings": {
        commands: {
          daemonStream: (path, streamId) => {
            started.push(streamId);
            return new Promise((resolve) => {
              release = () => resolve({ status: "ok", data: null });
            });
          },
          daemonStreamStop: (streamId) => {
            stopped.push(streamId);
            return Promise.resolve({ status: "ok", data: null });
          },
        },
      },
      "@tauri-apps/api/core": { Channel: FakeChannel },
    });
    const close = client.openSseStream("/api/v1/sessions/s1/stream", () => {});
    assert.equal(started.length, 1, "one stream opens immediately");

    // The daemon closing the upstream connection must NOT end live updates:
    // the bridge reconnects with a fresh stream id.
    release();
    await delay(400);
    assert.equal(started.length, 2, "end-of-stream triggers a reconnect");
    assert.notEqual(started[1], started[0], "reconnect uses a fresh stream id");

    // Disposing must cancel the pending stream AND stop all retries.
    close();
    assert.deepEqual(stopped, [started[1]]);
    release();
    await delay(600);
    assert.equal(started.length, 2, "no retry runs after dispose");
  } finally {
    globalThis.window = previousWindow;
  }
});

test("a delta from an already-finalized turn cannot append text after the durable message", async () => {
  const harness = createActionsHarness();
  try {
    harness.actions.attachSessionStream("s1");
    harness.emit({ session_id: "s1", turn_id: "t1", text: "Hello", reasoning: null });
    await delay(70);
    harness.emit({
      seq: 1,
      session_id: "s1",
      kind: { type: "assistant_message", data: { turn_id: "t1", text: "Hello" } },
    });
    assert.equal(harness.state.messages[0].text, "Hello");

    // The SSE connection is independent of the durable journal: a delta that
    // raced ahead (or a stale replay) for the settled turn must be dropped.
    harness.emit({ session_id: "s1", turn_id: "t1", text: " STALE", reasoning: null });
    await delay(70);
    assert.equal(harness.state.messages.length, 1);
    assert.equal(harness.state.messages[0].text, "Hello", "finalized turn rejects deltas");

    // A new turn still streams normally.
    harness.emit({ session_id: "s1", turn_id: "t2", text: "Next answer", reasoning: null });
    await delay(70);
    assert.equal(harness.state.messages.length, 2);
    assert.equal(harness.state.messages[1].text, "Next answer");
  } finally {
    harness.cleanup();
  }
});

test("a durable message from another turn never overwrites the streaming bubble", async () => {
  const harness = createActionsHarness();
  try {
    harness.actions.attachSessionStream("s1");
    harness.emit({ session_id: "s1", turn_id: "t2", text: "Streaming live", reasoning: null });
    await delay(70);
    assert.equal(harness.state.messages[0].text, "Streaming live");

    harness.emit({
      seq: 1,
      session_id: "s1",
      kind: { type: "assistant_message", data: { turn_id: "t1", text: "Other turn answer" } },
    });
    await delay(70);
    const live = harness.state.messages.find((message) => message.text === "Streaming live");
    assert.ok(live, "the provisional bubble of the live turn must survive");
    const other = harness.state.messages.find((message) => message.text === "Other turn answer");
    assert.ok(other, "the durable message of the other turn is present");
  } finally {
    harness.cleanup();
  }
});

test("a provisional bubble with tool rows keeps its tools when the turn is cancelled", async () => {
  const harness = createActionsHarness();
  try {
    harness.actions.attachSessionStream("s1");
    // Tool rows were produced by applied journal events whose seq numbers are
    // already consumed; polling will never redeliver them, so the bubble may
    // not be popped wholesale.
    harness.state.messages = [
      {
        role: "assistant",
        text: "partial answer",
        tools: [{ callId: "c1", tool: "read_file", ok: true, output: "data" }],
        streaming: true,
      },
    ];
    harness.emit({
      seq: 1,
      session_id: "s1",
      kind: { type: "turn_cancelled", data: { turn_id: "t1", reason: "user" } },
    });
    await delay(70);
    assert.equal(harness.state.messages.length, 2, "bubble kept, cancellation note appended");
    const message = harness.state.messages[0];
    assert.equal(message.role, "assistant");
    assert.equal(message.tools.length, 1, "tool rows survive the cancel");
    assert.equal(message.tools[0].tool, "read_file");
    assert.equal(message.text, "", "unproven provisional text is dropped");
    assert.equal(message.streaming, undefined, "the bubble is no longer streaming");
  } finally {
    harness.cleanup();
  }
});

test("a cancel resolving after a session switch cannot clear the new session stream", async () => {
  let releaseCancel = null;
  const harness = createActionsHarness(
    () =>
      new Promise((resolve) => {
        releaseCancel = resolve;
      }),
  );
  try {
    harness.actions.attachSessionStream("s1");
    const stopPromise = harness.actions.stopTurn();

    // Switch sessions while the cancel HTTP call is still in flight.
    harness.state.session = "s2";
    harness.state.selectionEpoch += 1;
    harness.store.clearStreamingDeltas();
    harness.state.messages = [
      { role: "assistant", text: "new session answer", tools: [], streaming: true },
    ];

    releaseCancel?.({});
    await stopPromise;
    await delay(50);
    assert.equal(
      harness.state.messages.length,
      1,
      "the late cancel must not clear the newly selected session's bubble",
    );
    assert.equal(harness.state.messages[0].text, "new session answer");
  } finally {
    harness.cleanup();
  }
});

test("a finished stream is not stopped again after the disposer runs", async () => {
  const calls = [];
  class FakeChannel {
    constructor() {
      this.onmessage = () => {};
    }
  }
  const previousWindow = globalThis.window;
  globalThis.window = {
    __TAURI_INTERNALS__: {},
    location: { search: "" },
  };
  try {
    const client = loadTsModule("src/api/client.ts", {
      "../bindings": {
        commands: {
          daemonStream: (path, streamId) => {
            calls.push({ kind: "start", streamId });
            return Promise.resolve({ status: "ok", data: null });
          },
          daemonStreamStop: (streamId) => {
            calls.push({ kind: "stop", streamId });
            return Promise.resolve({ status: "ok", data: null });
          },
        },
      },
      "@tauri-apps/api/core": { Channel: FakeChannel },
    });
    const close = client.openSseStream("/api/v1/sessions/s1/stream", () => {});
    await delay(30);
    close();
    await delay(10);
    assert.deepEqual(
      calls.filter((call) => call.kind === "stop"),
      [],
      "stopping an already-finished id would occupy a pending-stop slot the registry reserves for real pre-registration stops",
    );
  } finally {
    globalThis.window = previousWindow;
  }
});

test("deltas buffered before an error cannot reopen the bubble", async () => {
  const harness = createActionsHarness();
  try {
    harness.actions.attachSessionStream("s1");
    harness.emit({ session_id: "s1", turn_id: "t9", text: "buffered", reasoning: null });
    // Same tick: the delta still sits in the coalescing buffer, so the
    // rendered bubble has not claimed the turn yet when the error lands.
    harness.emit({
      seq: 1,
      session_id: "s1",
      kind: { type: "error", data: { error: { message: "boom", code: "backend" } } },
    });
    harness.emit({ session_id: "s1", turn_id: "t9", text: "ghost", reasoning: null });
    await delay(120);
    assert.ok(
      !harness.state.messages.some((message) => message.streaming),
      "no provisional bubble survives the error",
    );
    assert.ok(
      !harness.state.messages.some((message) => message.text.includes("ghost")),
      "the finalized buffered turn must reject its late delta",
    );
  } finally {
    harness.cleanup();
  }
});

test("a cancel resolving after a steer cannot clear the newer turn's bubble", async () => {
  let releaseCancel = null;
  const harness = createActionsHarness(
    () =>
      new Promise((resolve) => {
        releaseCancel = resolve;
      }),
  );
  try {
    harness.actions.attachSessionStream("s1");
    harness.emit({ session_id: "s1", turn_id: "t1", text: "old answer", reasoning: null });
    await delay(70);
    const stopPromise = harness.actions.stopTurn();
    // A steer starts a newer turn in the same session while the cancel
    // request is still awaiting its response.
    harness.emit({ session_id: "s1", turn_id: "t2", text: "new answer", reasoning: null });
    await delay(70);
    releaseCancel?.({ turnId: "t1" });
    await stopPromise;
    await delay(50);
    const live = harness.state.messages.find((message) => message.text === "new answer");
    assert.ok(live, "the newer turn's provisional bubble must survive the old cancel");
    assert.equal(live.streaming, true, "the newer turn is still live");
  } finally {
    harness.cleanup();
  }
});
