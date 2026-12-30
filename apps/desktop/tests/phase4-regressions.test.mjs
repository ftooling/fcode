// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Phase 4 regressions: rapid double-submit serialization and graceful
// HTTP 409 SessionBusy queueing in the Desktop session actions.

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
      const names = /\{([^}]+)\}/.exec(statement)?.[1] ?? "";
      const bound = names
        .split(",")
        .map((part) => part.trim().split(/\s+as\s+/).pop()?.trim())
        .filter(Boolean)
        .join(", ");
      return `const { ${bound} } = globalThis.__phase4Stubs[${JSON.stringify(spec)}];`;
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const body = `"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`;
  const factory = new Function(body);
  const previous = globalThis.__phase4Stubs;
  globalThis.__phase4Stubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__phase4Stubs = previous;
  }
}

const { createSelectionQueue } = loadTsModule("src/lib/selection-queue.ts");

function createActionsModule() {
  const promptEl = {
    value: "",
    focused: false,
    focus() {
      this.focused = true;
    },
    dispatchEvent() {
      return true;
    },
  };
  const state = {
    session: "session-1",
    sessionSummary: null,
    sessionStatus: "idle",
    selectionEpoch: 0,
    pending: false,
    creating: false,
    attachments: [],
    messages: [],
    events: [],
    lastSeq: 0,
    title: "test",
    cwd: "/tmp/project",
    discoveredRepos: [],
    selectedRepoPath: null,
    queuedPrompts: [],
    queuedPrompt: null,
    workspaceFiles: [],
    activeEnvironmentId: "local",
    model: "mock/model",
    reasoning: "high",
    turnMaxSteps: null,
    turnMaxTokens: null,
    turnModel: "",
    sessionRuntimeMode: "",
    sessionSystemPromptAppend: "",
    sessionMaxSteps: null,
    sessionMaxTokens: null,
    sessionTrustMcp: false,
    sessionMcpServers: [],
    diff: [],
    diffCall: null,
    diffPath: null,
    approval: null,
    swarm: null,
    swarmRuns: [],
    sessionMcp: null,
    activeVertical: null,
    verticalPanelData: {},
    sessionNotes: [],
    inspector: "swarm",
    sideTab: "sessions",
    pendingUserImages: [],
  };
  const toasts = [];
  const calls = [];
  const history = [];
  const selectionQueue = createSelectionQueue();
  globalThis.localStorage = createStorage();
  const hooks = {
    renderChat: () => {},
    renderInspector: () => {},
    renderSidePanel: () => {},
    renderWorkspaceTabs: () => {},
    toast: (message) => toasts.push(message),
    showShellView: () => {},
    setInspector: () => {},
  };
  let apiGetImpl = async (path) => (path.includes("/events") ? { events: [] } : {});
  let apiPostImpl = async () => ({});
  let parseMentionPathsImpl = () => [];
  const stubs = {
    "../api/client": {
      apiGet: async (path) => apiGetImpl(path),
      apiPost: async (path, body) => {
        calls.push({ path, body });
        return apiPostImpl(path, body);
      },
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
    "../lib/composer-history": {
      pushPromptHistory: (text) => history.push(text),
    },
    "../lib/format": {
      formatId: (value) => String(value),
      humanStatus: (value) => String(value),
      modelWithEffort: (model) => model,
      statusClass: () => "",
      workspaceName: (path) => String(path).split("/").filter(Boolean).pop() ?? "",
    },
    "../lib/mentions": {
      parseMentionPaths: (text, files) => parseMentionPathsImpl(text, files),
    },
    "../lib/selection-queue": { selectionQueue },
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
    "./store": {
      clearStreamingDeltas: () => {},
      finalizeStreamTurn: () => {},
      provisionalStreamingTurn: () => null,
      streamingBufferTurn: () => null,
      flushStreamingDeltas: () => {},
      queueAssistantDelta: () => {},
      dequeuePrompt: () => {
        const next = state.queuedPrompts.shift() ?? null;
        state.queuedPrompt = state.queuedPrompts[0]?.text ?? null;
        return next;
      },
      enqueuePrompt: (text, kind = "follow-up", sessionId) => {
        const clean = String(text).trim();
        if (!clean) return;
        const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
        const origin = `${sessionId ?? ""}`.trim();
        const entry = origin
          ? { id, text: clean, kind, sessionId: origin }
          : { id, text: clean, kind };
        if (kind === "steer") state.queuedPrompts.unshift(entry);
        else state.queuedPrompts.push(entry);
        state.queuedPrompt = state.queuedPrompts[0]?.text ?? null;
      },
      removeQueuedPrompt: (id) => {
        state.queuedPrompts = state.queuedPrompts.filter((item) => item.id !== id);
      },
      setBaseModel: (model) => {
        state.model = model;
      },
      state,
    },
    "./actions-context": {
      el: (selector) => (selector === "#prompt" ? promptEl : null),
      hooks,
      pushSystemNote: () => {},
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
    toasts,
    calls,
    history,
    selectionQueue,
    prompt: promptEl,
    setApiGet: (fn) => {
      apiGetImpl = fn;
    },
    setApiPost: (fn) => {
      apiPostImpl = fn;
    },
    setParseMentionPaths: (fn) => {
      parseMentionPathsImpl = fn;
    },
  };
}

function createIntegratedActionsHarness() {
  const promptEl = {
    value: "",
    focused: false,
    placeholder: "",
    textContent: "",
    hidden: false,
    focus() {
      this.focused = true;
    },
    dispatchEvent() {
      return true;
    },
  };
  const makeEl = () => ({
    textContent: "",
    placeholder: "",
    hidden: false,
    focus() {},
    dispatchEvent() {
      return true;
    },
  });
  const state = {
    session: null,
    sessionSummary: null,
    sessionStatus: "idle",
    selectionEpoch: 0,
    pending: false,
    creating: false,
    attachments: [],
    messages: [],
    events: [],
    lastSeq: 0,
    title: "test",
    branch: "main",
    cwd: "/workspace/A",
    activeEnvironmentId: "local",
    discoveredEnvironments: [],
    workspaceFiles: [],
    discoveredRepos: [],
    selectedRepoPath: null,
    loadingMemory: false,
    queuedPrompts: [],
    queuedPrompt: null,
    model: "mock/model",
    reasoning: "high",
    turnMaxSteps: null,
    turnMaxTokens: null,
    turnModel: "",
    sessionRuntimeMode: "",
    sessionSystemPromptAppend: "",
    sessionMaxSteps: null,
    sessionMaxTokens: null,
    sessionTrustMcp: false,
    sessionMcpServers: [],
    diff: [],
    diffCall: null,
    diffPath: null,
    approval: null,
    approvalInspect: false,
    swarm: null,
    swarmRuns: [],
    sessionMcp: null,
    sessionSpend: null,
    activeVertical: null,
    verticalPanelData: {},
    sessionNotes: [],
    inspector: "swarm",
    sideTab: "sessions",
    pendingUserImages: [],
  };
  const toasts = [];
  const calls = [];
  const getPaths = [];
  const history = [];
  const selectionQueue = createSelectionQueue();
  globalThis.localStorage = createStorage();
  const hooks = {
    renderChat: () => {},
    renderInspector: () => {},
    renderSidePanel: () => {},
    renderWorkspaceTabs: () => {},
    toast: (message) => toasts.push(message),
    showShellView: () => {},
    setInspector: () => {},
  };
  let apiGetImpl = async (path) => {
    if (path.includes("/events")) return { events: [] };
    return {};
  };
  let apiPostImpl = async () => ({});
  let selectWorkspaceImpl = async (path) => ({ cwd: path, branch: "main" });
  let parseWorkspaceEnvironmentImpl = (raw) => ({
    kind: "local",
    isRemote: false,
    envId: "local",
    name: "",
    posixPath: "",
    rawPath: String(raw),
  });
  const stubs = {
    "@tauri-apps/plugin-dialog": { open: async () => null },
    "../api/client": {
      apiGet: async (path) => {
        getPaths.push(path);
        return apiGetImpl(path);
      },
      apiPost: async (path, body) => {
        calls.push({ path, body });
        return apiPostImpl(path, body);
      },
      apiDelete: async () => ({}),
      describeError: (error) => ({
        message: String(error?.message ?? error),
        details: JSON.stringify(error ?? {}),
        code: String(error?.code ?? ""),
      }),
      isTauri: () => false,
      selectWorkspace: (path) => selectWorkspaceImpl(path),
      openSseStream: () => () => {},
    },
    "../components/chat": { parseDiff: () => [] },
    "../components/importer-modal": { openImporterModal: () => {} },
    "../components/session-info": {
      copyResumeCommand: () => {},
      copySessionDetails: () => {},
      copySessionId: () => {},
      copySessionTranscript: () => {},
      openSessionInfo: () => {},
    },
    "../i18n": { t: (key) => key },
    "../lib/composer-history": {
      pushPromptHistory: (text) => history.push(text),
    },
    "../lib/format": {
      displayWorkspacePath: (value) => String(value),
      formatId: (value) => String(value),
      humanStatus: (value) => String(value),
      modelWithEffort: (model) => model,
      statusClass: () => "",
      workspaceName: (path) => String(path).split("/").filter(Boolean).pop() ?? "",
    },
    "../lib/mentions": {
      parseMentionPaths: (text, files) =>
        text.includes("@README.md") && files.includes("README.md") ? ["README.md"] : [],
    },
    "../lib/selection-queue": { selectionQueue },
    "../lib/session-transcript": { buildTranscriptMarkdown: () => "" },
    "../ui/remote-browser": { openRemoteBrowserModal: () => {} },
    "./actions-vertical": {
      activateVertical: async () => false,
      addSessionNote: async () => false,
      applyVerticalAccent: () => {},
      loadSessionNotes: async () => {},
      loadSessionVertical: async () => {},
      loadVerticalPanels: async () => {},
      loadVerticals: async () => {},
    },
    "./store": {
      state,
      dismissWorkspace: () => {},
      rememberWorkspace: () => {},
      clearStreamingDeltas: () => {},
      finalizeStreamTurn: () => {},
      provisionalStreamingTurn: () => null,
      streamingBufferTurn: () => null,
      flushStreamingDeltas: () => {},
      queueAssistantDelta: () => {},
      dequeuePrompt: () => {
        const next = state.queuedPrompts.shift() ?? null;
        state.queuedPrompt = state.queuedPrompts[0]?.text ?? null;
        return next;
      },
      enqueuePrompt: (text, kind = "follow-up", sessionId) => {
        const clean = String(text).trim();
        if (!clean) return;
        const origin = `${sessionId ?? ""}`.trim();
        const entry = { id: `q-${state.queuedPrompts.length}`, text: clean, kind };
        if (origin) entry.sessionId = origin;
        if (kind === "steer") state.queuedPrompts.unshift(entry);
        else state.queuedPrompts.push(entry);
        state.queuedPrompt = state.queuedPrompts[0]?.text ?? null;
      },
      removeQueuedPrompt: (id) => {
        state.queuedPrompts = state.queuedPrompts.filter((item) => item.id !== id);
      },
      setBaseModel: (model) => {
        state.model = model;
      },
    },
    "./actions-context": {
      el: (selector) => (selector === "#prompt" ? promptEl : makeEl()),
      hooks,
      pushSystemNote: () => {},
      syncWindowTitle: () => {},
    },
    "./actions-settings": {
      handleSettingsSlash: async () => false,
      patchSettings: async () => {},
      refreshCatalog: async () => {},
    },
    "./environments": {
      parseWorkspaceEnvironment: (raw) => parseWorkspaceEnvironmentImpl(raw),
      remoteWorkspacePath: (_id, _name, path) => path,
      wslUncPath: (_name, path) => String(path),
    },
  };
  const sessionStubs = {
    ...stubs,
    "./actions-workspace": { handleWorkspaceSlash: async () => false },
  };
  const sessionActions = loadTsModule("src/state/actions-session.ts", sessionStubs);
  const workspaceActions = loadTsModule("src/state/actions-workspace.ts", {
    ...stubs,
    "./actions-session": sessionActions,
  });
  return {
    state,
    toasts,
    calls,
    getPaths,
    history,
    prompt: promptEl,
    sessionActions,
    workspaceActions,
    setApiGet: (fn) => {
      apiGetImpl = fn;
    },
    setApiPost: (fn) => {
      apiPostImpl = fn;
    },
    setSelectWorkspace: (fn) => {
      selectWorkspaceImpl = fn;
    },
    setParseWorkspaceEnvironment: (fn) => {
      parseWorkspaceEnvironmentImpl = fn;
    },
  };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 10));

test("rapid double-submit queues the second prompt instead of racing the daemon", async () => {
  const harness = createActionsModule();
  let releaseFirst;
  harness.setApiPost(async (path, body) => {
    if (path.endsWith("/prompt") && body.text === "first prompt") {
      return new Promise((resolve) => {
        releaseFirst = () => resolve({ stop: "completed" });
      });
    }
    return { stop: "completed" };
  });
  const first = harness.actions.sendPrompt("first prompt");
  const second = harness.actions.sendPrompt("second prompt");
  await tick();
  assert.equal(harness.calls.filter((call) => call.path.endsWith("/prompt")).length, 1);
  assert.deepEqual(harness.state.queuedPrompts.map((item) => item.text), ["second prompt"]);
  releaseFirst();
  await Promise.all([first, second]);
  for (let attempt = 0; attempt < 20; attempt += 1) {
    if (harness.calls.filter((call) => call.path.endsWith("/prompt")).length >= 2) break;
    await tick();
  }
  const prompts = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.deepEqual(
    prompts.map((call) => call.body.text),
    ["first prompt", "second prompt"],
  );
});

test("HTTP 409 SessionBusy race backs off across repeated attempts without tight retry", async () => {
  const harness = createActionsModule();
  let attempts = 0;
  const attemptTimes = [];
  harness.setApiPost(async (path, body) => {
    if (path.endsWith("/prompt")) {
      attempts += 1;
      attemptTimes.push(Date.now());
      if (attempts <= 2) {
        throw {
          status: 409,
          code: "SessionBusy",
          message: "session session-1 already has an active turn",
        };
      }
      return { stop: "completed" };
    }
    return {};
  });
  await harness.actions.sendPrompt("keep this text");
  const promptCalls = () => harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.equal(promptCalls().length, 1, "409 race must not retry synchronously");
  assert.deepEqual(
    harness.state.queuedPrompts.map((item) => item.text),
    ["keep this text"],
  );
  await new Promise((resolve) => setTimeout(resolve, 60));
  assert.equal(promptCalls().length, 1, "queue drain must wait for backoff timer");
  for (let attempt = 0; attempt < 80; attempt += 1) {
    if (promptCalls().length >= 3 && harness.state.queuedPrompts.length === 0) break;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  const errors = harness.state.messages.filter((message) => message.role === "error");
  assert.deepEqual(errors, []);
  const prompts = promptCalls();
  assert.equal(prompts.length, 3);
  for (const prompt of prompts) assert.equal(prompt.body.text, "keep this text");
  assert.ok(attemptTimes[1] - attemptTimes[0] >= 120, "first retry must back off");
  assert.ok(attemptTimes[2] - attemptTimes[1] >= 120, "second retry must back off");
  assert.ok(harness.toasts.includes("status.queued"));
  assert.deepEqual(harness.state.queuedPrompts, []);
});

test("cancelled turn leaves the queued prompt intact and undispatched", async () => {
  const harness = createActionsModule();
  let releaseTurn;
  harness.setApiPost(async (path, body) => {
    if (path.endsWith("/prompt") && body.text === "active turn") {
      return new Promise((resolve) => {
        releaseTurn = () => resolve({ stop: "cancelled" });
      });
    }
    return {};
  });
  const active = harness.actions.sendPrompt("active turn");
  for (let attempt = 0; attempt < 20 && !releaseTurn; attempt += 1) {
    await tick();
  }
  assert.ok(releaseTurn, "active prompt should be in flight");
  await harness.actions.sendPrompt("queued after cancel");
  await harness.actions.stopTurn();
  releaseTurn();
  await active;
  await new Promise((resolve) => setTimeout(resolve, 80));
  const prompts = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.equal(prompts.length, 1);
  assert.deepEqual(
    harness.state.queuedPrompts.map((item) => item.text),
    ["queued after cancel"],
  );
});

test("fatal backend error leaves the queued prompt intact and undispatched", async () => {
  const harness = createActionsModule();
  let failTurn;
  harness.setApiPost(async (path, body) => {
    if (path.endsWith("/prompt") && body.text === "fatal turn") {
      return new Promise((_, reject) => {
        failTurn = () =>
          reject({
            status: 502,
            code: "Backend",
            message: "model backend failed: boom",
          });
      });
    }
    return {};
  });
  const active = harness.actions.sendPrompt("fatal turn");
  for (let attempt = 0; attempt < 20 && !failTurn; attempt += 1) {
    await tick();
  }
  assert.ok(failTurn, "active prompt should be in flight");
  await harness.actions.sendPrompt("queued after fatal");
  failTurn();
  await active;
  await new Promise((resolve) => setTimeout(resolve, 80));
  const prompts = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.equal(prompts.length, 1);
  assert.deepEqual(
    harness.state.queuedPrompts.map((item) => item.text),
    ["queued after fatal"],
  );
});

test("repo selection can return to the parent workspace by clearing cwd", async () => {
  const harness = createActionsModule();
  harness.state.discoveredRepos = [
    { path: "/tmp/project", name: "project", is_root: true },
    { path: "/tmp/project/child", name: "child", is_root: false },
  ];
  harness.state.selectedRepoPath = "/tmp/project/child";
  await harness.actions.syncSelectedRepoToDaemon();
  harness.state.selectedRepoPath = harness.state.cwd;
  await harness.actions.syncSelectedRepoToDaemon();
  const cwdCalls = harness.calls.filter((call) => call.path.endsWith("/cwd"));
  assert.equal(cwdCalls.length, 2);
  assert.equal(cwdCalls[0].body.cwd, "/tmp/project/child");
  assert.equal(cwdCalls[1].body.cwd, "");
});

test("failed child repo cwd POST surfaces toast and rolls UI selection back", async () => {
  const harness = createActionsModule();
  harness.state.discoveredRepos = [
    { path: "/tmp/project", name: "project", is_root: true },
    { path: "/tmp/project/deleted-child", name: "deleted-child", is_root: false },
  ];
  harness.state.selectedRepoPath = "/tmp/project/deleted-child";
  harness.setApiPost(async (path) => {
    if (path.endsWith("/cwd")) {
      throw {
        status: 400,
        code: "InvalidRequest",
        message: "cwd canonicalize: deleted child repo",
      };
    }
    return {};
  });
  await harness.actions.syncSelectedRepoToDaemon();
  assert.ok(harness.toasts.includes("repos.selectFailed"));
  assert.equal(harness.state.selectedRepoPath, "/tmp/project");
});

test("repo sync serializes in-flight requests and posts the latest selection in order", async () => {
  const harness = createActionsModule();
  harness.state.discoveredRepos = [
    { path: "/tmp/project", name: "project", is_root: true },
    { path: "/tmp/project/child", name: "child", is_root: false },
  ];
  harness.state.selectedRepoPath = "/tmp/project/child";
  let releaseFirst;
  const cwdBodies = [];
  harness.setApiPost(async (path, body) => {
    if (path.endsWith("/cwd")) {
      cwdBodies.push(body.cwd);
      if (cwdBodies.length === 1) {
        await new Promise((resolve) => {
          releaseFirst = resolve;
        });
      }
    }
    return {};
  });
  const first = harness.actions.syncSelectedRepoToDaemon("session-1");
  for (let attempt = 0; attempt < 20 && !releaseFirst; attempt += 1) await tick();
  assert.ok(releaseFirst, "first cwd request should be in flight");
  const duplicate = harness.actions.syncSelectedRepoToDaemon("session-1");
  harness.state.selectedRepoPath = "/tmp/project";
  const latest = harness.actions.syncSelectedRepoToDaemon("session-1");
  await tick();
  assert.equal(cwdBodies.length, 1, "later syncs must wait for the in-flight request");
  releaseFirst();
  await Promise.all([first, duplicate, latest]);
  assert.deepEqual(cwdBodies, ["/tmp/project/child", ""]);
});

test("daemon reconnect invalidates cached repository confirmations", async () => {
  const harness = createActionsModule();
  harness.state.selectedRepoPath = "/tmp/project/child";
  await harness.actions.syncSelectedRepoToDaemon("session-1");
  harness.actions.invalidateActiveRepoConfirmations();
  await harness.actions.syncSelectedRepoToDaemon("session-1");
  const cwdCalls = harness.calls.filter((call) => call.path.endsWith("/cwd"));
  assert.equal(cwdCalls.length, 2);
  assert.equal(cwdCalls[0].body.cwd, "/tmp/project/child");
  assert.equal(cwdCalls[1].body.cwd, "/tmp/project/child");
});

test("sendPrompt keeps the captured session when a switch happens during repo sync", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-A";
  harness.state.selectionEpoch = 1;
  harness.state.selectedRepoPath = "/tmp/project/child";
  let releaseCwd;
  harness.setApiPost(async (path) => {
    if (path.endsWith("/cwd")) {
      return new Promise((resolve) => {
        releaseCwd = () => resolve({});
      });
    }
    if (path.endsWith("/prompt")) return { stop: "completed" };
    return {};
  });
  const pending = harness.actions.sendPrompt("session A prompt");
  for (let attempt = 0; attempt < 20 && !releaseCwd; attempt += 1) await tick();
  assert.ok(releaseCwd, "repo sync should be in flight");
  harness.state.session = "session-B";
  harness.state.selectionEpoch = 2;
  releaseCwd();
  await pending;
  const prompts = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.equal(
    prompts.some((call) => call.path.includes("/sessions/session-B/prompt")),
    false,
  );
  assert.equal(
    prompts.some((call) => call.path.includes("/sessions/session-A/prompt")),
    false,
  );
  assert.ok(
    harness.state.queuedPrompts.some(
      (item) => item.text === "session A prompt" && item.sessionId === "session-A",
    ),
  );
});

test("cancelled session creation restores the submitted prompt to the composer", async () => {
  const harness = createActionsModule();
  harness.state.session = null;
  harness.state.selectionEpoch = 1;
  harness.state.attachments = [
    { name: "diagram.png", kind: "image", dataBase64: "AAAA", mimeType: "image/png" },
  ];
  let releaseCreate;
  harness.setApiPost(async (path) => {
    if (path === "/api/v1/sessions") {
      return new Promise((resolve) => {
        releaseCreate = () => resolve({ session: { id: "session-cancelled" } });
      });
    }
    return {};
  });
  const pending = harness.actions.sendPrompt("keep this prompt");
  for (let attempt = 0; attempt < 20 && !releaseCreate; attempt += 1) await tick();
  assert.ok(releaseCreate, "session creation should be in flight");
  harness.actions.newDraft();
  await pending;
  assert.equal(harness.prompt.value, "keep this prompt");
  assert.equal(harness.prompt.focused, true);
  assert.equal(harness.state.attachments.length, 1);
  assert.equal(harness.state.attachments[0].name, "diagram.png");
  assert.ok(harness.toasts.includes("composer.promptRestored"));
  assert.equal(harness.calls.filter((call) => call.path.endsWith("/prompt")).length, 0);
  releaseCreate();
  await tick();
});

test("newer composer draft survives cancelled session creation and keeps failed prompt in history", async () => {
  const harness = createActionsModule();
  harness.state.session = null;
  harness.state.selectionEpoch = 1;
  harness.state.attachments = [
    { name: "diagram.png", kind: "image", dataBase64: "AAAA", mimeType: "image/png" },
  ];
  let releaseCreate;
  harness.setApiPost(async (path) => {
    if (path === "/api/v1/sessions") {
      return new Promise((resolve) => {
        releaseCreate = () => resolve({ session: { id: "session-cancelled" } });
      });
    }
    return {};
  });
  const pending = harness.actions.sendPrompt("earlier failed prompt");
  for (let attempt = 0; attempt < 20 && !releaseCreate; attempt += 1) await tick();
  assert.ok(releaseCreate, "session creation should be in flight");
  harness.prompt.value = "newer draft while waiting";
  harness.state.attachments = [
    { name: "fresh.txt", kind: "file", path: "/tmp/fresh.txt" },
  ];
  harness.actions.newDraft();
  await pending;
  assert.equal(harness.prompt.value, "newer draft while waiting");
  assert.deepEqual(
    harness.state.attachments.map((item) => item.name),
    ["fresh.txt"],
  );
  assert.deepEqual(harness.history, ["earlier failed prompt"]);
  assert.ok(harness.toasts.includes("composer.promptKept"));
  assert.equal(harness.toasts.includes("composer.promptRestored"), false);
  assert.equal(harness.calls.filter((call) => call.path.endsWith("/prompt")).length, 0);
  releaseCreate();
  await tick();
});

test("first prompt resolves mentions against its originating workspace after a switch", async () => {
  const harness = createActionsModule();
  harness.state.session = null;
  harness.state.selectionEpoch = 1;
  harness.state.cwd = "/workspace/A";
  harness.state.activeEnvironmentId = "local";
  harness.state.workspaceFiles = [];
  harness.setParseMentionPaths((text, files) =>
    text.includes("@README.md") && files.includes("README.md") ? ["README.md"] : [],
  );
  const getPaths = [];
  let releaseCreate;
  harness.setApiGet(async (path) => {
    getPaths.push(path);
    if (path.startsWith("/api/v1/files?")) return { files: ["README.md"] };
    if (path.startsWith("/api/v1/files/content?")) {
      return {
        content: path.includes(encodeURIComponent("/workspace/A"))
          ? "# workspace A readme"
          : "# workspace B readme",
      };
    }
    if (path.includes("/events")) return { events: [] };
    return {};
  });
  harness.setApiPost(async (path) => {
    if (path === "/api/v1/sessions") {
      return new Promise((resolve) => {
        releaseCreate = () => resolve({ session: { id: "session-new" } });
      });
    }
    if (path.endsWith("/prompt")) return { stop: "completed" };
    return {};
  });
  const pending = harness.actions.sendPrompt("inspect @README.md");
  for (let attempt = 0; attempt < 20 && !releaseCreate; attempt += 1) await tick();
  assert.ok(releaseCreate, "session creation should be in flight");
  const switching = harness.actions.switchSession("session-B");
  harness.state.cwd = "/workspace/B";
  harness.state.activeEnvironmentId = "ssh:b";
  harness.state.workspaceFiles = [];
  releaseCreate();
  await Promise.all([pending, switching]);
  const prompts = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.equal(prompts.length, 1);
  assert.equal(prompts[0].path, "/api/v1/sessions/session-new/prompt");
  assert.match(prompts[0].body.text, /# workspace A readme/);
  assert.equal(prompts[0].body.text.includes("workspace B"), false);
  const authorize = harness.calls.find((call) => call.path === "/api/v1/workspaces/authorize");
  assert.equal(authorize.body.cwd, "/workspace/A");
  assert.equal(authorize.body.environment_id, "local");
  const fileGets = getPaths.filter((path) => path.startsWith("/api/v1/files"));
  assert.ok(fileGets.length >= 2);
  for (const path of fileGets) {
    assert.ok(path.includes(`cwd=${encodeURIComponent("/workspace/A")}`), path);
    assert.ok(path.includes("environment_id=local"), path);
  }
});

test("pending openWorkspace keeps session creation and mentions on the originating workspace", async () => {
  const harness = createIntegratedActionsHarness();
  harness.state.cwd = "/workspace/A";
  harness.state.activeEnvironmentId = "local";
  harness.state.workspaceFiles = [];
  harness.setParseWorkspaceEnvironment((raw) => {
    if (String(raw) === "/workspace/B") {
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
  });
  let releaseEnv;
  harness.setApiPost(async (path, body) => {
    if (path === "/api/v1/environments/active" && body?.id === "ssh:b") {
      await new Promise((resolve) => {
        releaseEnv = resolve;
      });
    }
    if (path === "/api/v1/sessions") return { session: { id: "session-new" } };
    if (path.endsWith("/prompt")) return { stop: "completed" };
    return {};
  });
  harness.setApiGet(async (path) => {
    if (path.startsWith("/api/v1/files?")) return { files: ["README.md"] };
    if (path.startsWith("/api/v1/files/content?")) {
      return {
        content: path.includes(encodeURIComponent("/workspace/A"))
          ? "# workspace A readme"
          : "# workspace B readme",
      };
    }
    if (path.includes("/events")) return { events: [] };
    return {};
  });

  const openingB = harness.workspaceActions.openWorkspace("/workspace/B");
  for (let attempt = 0; attempt < 20 && !releaseEnv; attempt += 1) await tick();
  assert.ok(releaseEnv, "workspace B environment sync should be pending");
  assert.equal(harness.state.cwd, "/workspace/A");

  const submitting = harness.sessionActions.sendPrompt("inspect @README.md");
  await tick();
  assert.equal(
    harness.calls.some((call) => call.path === "/api/v1/sessions"),
    false,
    "session creation should wait behind the pending workspace switch",
  );
  releaseEnv();
  await Promise.all([openingB, submitting]);

  const sessionCall = harness.calls.find((call) => call.path === "/api/v1/sessions");
  assert.ok(sessionCall, "session creation should complete");
  assert.equal(sessionCall.body.cwd, "/workspace/A");
  assert.equal(sessionCall.body.environment_id, "local");
  const promptCalls = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.equal(promptCalls.length, 1);
  assert.equal(promptCalls[0].path, "/api/v1/sessions/session-new/prompt");
  assert.match(promptCalls[0].body.text, /# workspace A readme/);
  assert.equal(promptCalls[0].body.text.includes("workspace B"), false);
  const authorize = harness.calls.find(
    (call) =>
      call.path === "/api/v1/workspaces/authorize" &&
      call.body.cwd === "/workspace/A" &&
      call.body.environment_id === "local",
  );
  assert.ok(authorize, "mention resolution should authorize the captured workspace");
  const contentPaths = harness.getPaths.filter((path) =>
    path.startsWith("/api/v1/files/content?"),
  );
  assert.ok(contentPaths.length >= 1);
  for (const path of contentPaths) {
    assert.ok(path.includes(`cwd=${encodeURIComponent("/workspace/A")}`), path);
    assert.ok(path.includes("environment_id=local"), path);
  }
});

test("session activation commits its captured workspace environment and files", async () => {
  const harness = createIntegratedActionsHarness();
  harness.state.cwd = "/workspace/A";
  harness.state.activeEnvironmentId = "local";
  harness.state.workspaceFiles = [];
  harness.setParseWorkspaceEnvironment((raw) => {
    if (String(raw) === "/workspace/B") {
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
  });
  let releaseEnv;
  harness.setApiPost(async (path, body) => {
    if (path === "/api/v1/environments/active" && body?.id === "ssh:b") {
      await new Promise((resolve) => {
        releaseEnv = resolve;
      });
    }
    if (path === "/api/v1/sessions") return { session: { id: "session-new" } };
    if (path.endsWith("/prompt")) return { stop: "completed" };
    return {};
  });
  harness.setApiGet(async (path) => {
    if (path.startsWith("/api/v1/files?")) {
      return {
        files: path.includes(`cwd=${encodeURIComponent("/workspace/A")}`)
          ? ["README.md"]
          : ["B.md"],
      };
    }
    if (path.startsWith("/api/v1/files/content?")) {
      return {
        content: path.includes(encodeURIComponent("/workspace/A"))
          ? "# workspace A readme"
          : "# workspace B readme",
      };
    }
    if (path === "/api/v1/sessions/session-new") {
      return {
        summary: {
          id: "session-new",
          title: "new",
          status: "idle",
          cwd: "/workspace/A",
        },
      };
    }
    if (path.includes("/events")) return { events: [] };
    return {};
  });

  const openingB = harness.workspaceActions.openWorkspace("/workspace/B");
  for (let attempt = 0; attempt < 20 && !releaseEnv; attempt += 1) await tick();
  assert.ok(releaseEnv, "workspace B environment sync should be pending");
  const submitting = harness.sessionActions.sendPrompt("first prompt");
  await tick();
  assert.equal(
    harness.calls.some((call) => call.path === "/api/v1/sessions"),
    false,
    "session creation should wait behind the pending workspace switch",
  );
  releaseEnv();
  await Promise.all([openingB, submitting]);
  await tick();

  assert.equal(harness.state.session, "session-new");
  assert.equal(harness.state.cwd, "/workspace/A");
  assert.equal(harness.state.activeEnvironmentId, "local");
  assert.equal(harness.state.workspaceFiles.includes("B.md"), false);

  await harness.sessionActions.sendPrompt("inspect @README.md");
  const promptCalls = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.equal(promptCalls.length, 2);
  assert.match(promptCalls[1].body.text, /# workspace A readme/);
  assert.equal(promptCalls[1].body.text.includes("workspace B"), false);
  const badRequests = [
    ...harness.calls.filter(
      (call) =>
        call.path.includes(`cwd=${encodeURIComponent("/workspace/A")}`) &&
        call.path.includes("environment_id=ssh:b"),
    ),
    ...harness.getPaths.filter(
      (path) =>
        path.includes(`cwd=${encodeURIComponent("/workspace/A")}`) &&
        path.includes("environment_id=ssh:b"),
    ),
    ...harness.calls.filter(
      (call) => call.body?.cwd === "/workspace/A" && call.body?.environment_id === "ssh:b",
    ),
  ];
  assert.deepEqual(badRequests, []);
  assert.ok(
    harness.calls.some(
      (call) =>
        call.path === "/api/v1/workspaces/authorize" &&
        call.body.cwd === "/workspace/A" &&
        call.body.environment_id === "local",
    ),
    "next mention request should use the committed local environment",
  );
});

test("session selection commits while workspace file refresh is pending", async () => {
  const harness = createIntegratedActionsHarness();
  harness.state.session = null;
  harness.state.cwd = "/workspace/A";
  harness.state.activeEnvironmentId = "local";
  let releaseFiles;
  let markFilesStarted;
  const filesStarted = new Promise((resolve) => {
    markFilesStarted = resolve;
  });
  harness.setApiGet(async (path) => {
    if (path.startsWith("/api/v1/files?")) {
      markFilesStarted();
      await new Promise((resolve) => {
        releaseFiles = resolve;
      });
      return { files: ["late-b.txt"] };
    }
    if (path === "/api/v1/sessions/session-B") {
      return {
        summary: {
          id: "session-B",
          title: "B",
          status: "idle",
          cwd: "/workspace/A",
        },
      };
    }
    if (path.includes("/events")) return { events: [] };
    return {};
  });
  harness.setApiPost(async () => ({}));

  const opening = harness.workspaceActions.openWorkspace("/workspace/B");
  const started = await Promise.race([
    filesStarted.then(() => true),
    new Promise((resolve) => setTimeout(() => resolve(false), 200)),
  ]);
  assert.equal(started, true, "workspace file refresh should start after the commit");
  assert.ok(releaseFiles, "workspace file refresh should stay pending");
  assert.equal(harness.state.cwd, "/workspace/B");
  assert.equal(harness.state.session, null);

  const switching = harness.sessionActions.switchSession("session-B");
  for (let attempt = 0; attempt < 20 && harness.state.session !== "session-B"; attempt += 1) {
    await tick();
  }
  assert.equal(harness.state.session, "session-B");
  for (let attempt = 0; attempt < 20 && harness.state.cwd !== "/workspace/A"; attempt += 1) {
    await tick();
  }
  releaseFiles();
  await Promise.all([opening, switching]);
  await tick();
  assert.equal(harness.state.session, "session-B");
  assert.equal(harness.state.workspaceFiles.includes("late-b.txt"), false);
});

test("busy-409 retry stays bound to its originating session after a switch", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-A";
  harness.state.selectionEpoch = 1;
  harness.setApiPost(async (path) => {
    if (path.endsWith("/prompt")) {
      throw {
        status: 409,
        code: "SessionBusy",
        message: "session session-A already has an active turn",
      };
    }
    return {};
  });
  await harness.actions.sendPrompt("rejected from A");
  assert.equal(harness.state.queuedPrompts.length, 1);
  assert.equal(harness.state.queuedPrompts[0].sessionId, "session-A");
  harness.state.session = "session-B";
  harness.state.selectionEpoch = 2;
  await new Promise((resolve) => setTimeout(resolve, 350));
  const prompts = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.equal(prompts.length, 1);
  assert.ok(prompts.every((call) => call.path.includes("/sessions/session-A/prompt")));
  assert.deepEqual(
    harness.state.queuedPrompts.map((item) => item.text),
    ["rejected from A"],
  );
});

test("native Tauri status 0 SessionBusy triggers queue recovery and backoff", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-1";
  const promptTimes = [];
  harness.setApiPost(async (path) => {
    if (path.endsWith("/prompt")) {
      promptTimes.push(Date.now());
      if (promptTimes.length === 1) {
        throw {
          status: 0,
          code: "SessionBusy",
          message: "daemon HTTP 409 SessionBusy: session already has an active turn",
        };
      }
      return { stop: "completed" };
    }
    return {};
  });
  await harness.actions.sendPrompt("native busy prompt");
  assert.equal(promptTimes.length, 1);
  assert.equal(harness.state.queuedPrompts.length, 1);
  assert.equal(
    harness.state.events.some((event) => event.kind?.type === "error"),
    false,
  );
  await new Promise((resolve) => setTimeout(resolve, 350));
  assert.equal(promptTimes.length, 2);
  assert.ok(promptTimes[1] - promptTimes[0] >= 120);
  assert.equal(harness.state.queuedPrompts.length, 0);
});

test("syncSelectedRepoToDaemon aborts if state.session changes during in-flight wait", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-A";
  harness.state.selectedRepoPath = "/tmp/project/child-x";
  let releaseFirst;
  const cwdBodies = [];
  harness.setApiPost(async (path, body) => {
    if (path.endsWith("/cwd")) {
      cwdBodies.push({ path, cwd: body.cwd });
      if (cwdBodies.length === 1) {
        await new Promise((resolve) => {
          releaseFirst = resolve;
        });
      }
    }
    return {};
  });
  const first = harness.actions.syncSelectedRepoToDaemon("session-A");
  for (let attempt = 0; attempt < 20 && !releaseFirst; attempt += 1) await tick();
  assert.ok(releaseFirst, "first cwd request should be in flight");
  const waitingForA = harness.actions.syncSelectedRepoToDaemon("session-A");
  harness.state.session = "session-B";
  harness.state.selectedRepoPath = "/tmp/project/child-z";
  releaseFirst();
  await Promise.all([first, waitingForA]);
  assert.deepEqual(cwdBodies, [
    { path: "/api/v1/sessions/session-A/cwd", cwd: "/tmp/project/child-x" },
  ]);
});

test("native busy retry stays paused when Stop was requested", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-1";
  let rejectBusy;
  let promptCalls = 0;
  harness.setApiPost(async (path) => {
    if (path.endsWith("/prompt")) {
      promptCalls += 1;
      return new Promise((_, reject) => {
        rejectBusy = () =>
          reject({
            status: 0,
            code: "SessionBusy",
            message: "daemon HTTP 409 SessionBusy: session already has an active turn",
          });
      });
    }
    if (path.endsWith("/cancel")) return {};
    return {};
  });
  const pending = harness.actions.sendPrompt("stop while busy");
  for (let attempt = 0; attempt < 20 && !rejectBusy; attempt += 1) await tick();
  assert.ok(rejectBusy, "prompt request should be in flight");
  await harness.actions.stopTurn();
  rejectBusy();
  await pending;
  await new Promise((resolve) => setTimeout(resolve, 350));
  assert.equal(promptCalls, 1);
  assert.deepEqual(
    harness.state.queuedPrompts.map((item) => item.text),
    ["stop while busy"],
  );
});

test("first prompt stays bound to the session created before a queued switch", async () => {
  const harness = createActionsModule();
  harness.state.session = null;
  let releaseCreate;
  harness.setApiPost(async (path) => {
    if (path === "/api/v1/sessions") {
      return new Promise((resolve) => {
        releaseCreate = () => resolve({ session: { id: "session-created" } });
      });
    }
    if (path.endsWith("/prompt")) return { stop: "completed" };
    return {};
  });
  const sending = harness.actions.sendPrompt("first prompt");
  for (let attempt = 0; attempt < 20 && !releaseCreate; attempt += 1) await tick();
  assert.ok(releaseCreate, "session creation should be pending");
  const switching = harness.actions.switchSession("session-B");
  releaseCreate();
  await Promise.all([sending, switching]);
  const prompts = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.deepEqual(
    prompts.map((call) => call.path),
    ["/api/v1/sessions/session-created/prompt"],
  );
  assert.equal(harness.state.session, "session-B");
});

test("newer session selection is not blocked by slow events hydration", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-old";
  let releaseEvents;
  harness.setApiGet(async (path) => {
    if (path.includes("/sessions/session-A/events")) {
      return new Promise((resolve) => {
        releaseEvents = () =>
          resolve({
            events: [
              { seq: 1, kind: { type: "user_message", data: { text: "stale A" } } },
            ],
          });
      });
    }
    if (path.includes("/events")) return { events: [] };
    return {};
  });
  const selectingA = harness.actions.switchSession("session-A");
  for (let attempt = 0; attempt < 20 && !releaseEvents; attempt += 1) await tick();
  assert.ok(releaseEvents, "session A hydration should be pending");
  const selectingB = harness.actions.switchSession("session-B");
  for (let attempt = 0; attempt < 20 && harness.state.session !== "session-B"; attempt += 1) {
    await tick();
  }
  assert.equal(harness.state.session, "session-B");
  releaseEvents();
  await Promise.all([selectingA, selectingB]);
  assert.equal(harness.state.session, "session-B");
  assert.equal(
    harness.state.messages.some((message) => message.text === "stale A"),
    false,
  );
});

test("createSession stops stale creation after repo sync when selection changes", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-A";
  harness.state.selectionEpoch = 5;
  harness.state.selectedRepoPath = "/tmp/project/child";
  harness.state.events = [{ seq: 9, kind: { type: "user_message" } }];
  harness.state.messages = [{ role: "user", text: "keep B", tools: [] }];
  let releaseCwd;
  harness.setApiPost(async (path) => {
    if (path === "/api/v1/sessions") return { session: { id: "session-new" } };
    if (path.endsWith("/cwd")) {
      return new Promise((resolve) => {
        releaseCwd = () => resolve({});
      });
    }
    return {};
  });
  const pending = harness.actions.createSession();
  for (let attempt = 0; attempt < 20 && !releaseCwd; attempt += 1) await tick();
  assert.ok(releaseCwd, "repo sync should be in flight");
  harness.state.session = "session-B";
  harness.state.selectionEpoch = 7;
  releaseCwd();
  await pending;
  assert.equal(harness.state.session, "session-B");
  assert.equal(harness.state.events.length, 1);
  assert.deepEqual(
    harness.state.messages.map((message) => message.text),
    ["keep B"],
  );
});

test("session B follow-up drains past session A paused queue head", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-B";
  harness.state.queuedPrompts = [
    { id: "a", text: "A paused", kind: "follow-up", sessionId: "session-A" },
    { id: "b", text: "B follow", kind: "follow-up", sessionId: "session-B" },
  ];
  harness.state.queuedPrompt = "A paused";
  harness.setApiPost(async () => ({ stop: "completed" }));
  await harness.actions.sendPrompt("B trigger");
  const promptTexts = () =>
    harness.calls
      .filter((call) => call.path.endsWith("/prompt"))
      .map((call) => call.body.text);
  for (let attempt = 0; attempt < 40; attempt += 1) {
    if (promptTexts().length >= 2) break;
    await tick();
  }
  assert.deepEqual(promptTexts(), ["B trigger", "B follow"]);
  assert.deepEqual(
    harness.state.queuedPrompts.map((item) => item.text),
    ["A paused"],
  );
});

test("completed turn in session A does not drain session B paused queue", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-A";
  harness.state.selectionEpoch = 1;
  let releaseTurn;
  harness.setApiPost(async (path, body) => {
    if (path.endsWith("/prompt") && body.text === "A turn") {
      return new Promise((resolve) => {
        releaseTurn = () => resolve({ stop: "completed" });
      });
    }
    return { stop: "completed" };
  });
  const active = harness.actions.sendPrompt("A turn");
  for (let attempt = 0; attempt < 20 && !releaseTurn; attempt += 1) await tick();
  assert.ok(releaseTurn, "session A turn should be in flight");
  harness.state.session = "session-B";
  harness.state.selectionEpoch = 2;
  harness.state.queuedPrompts = [
    { id: "b", text: "B paused", kind: "follow-up", sessionId: "session-B" },
  ];
  harness.state.queuedPrompt = "B paused";
  releaseTurn();
  await active;
  await new Promise((resolve) => setTimeout(resolve, 80));
  const prompts = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.deepEqual(
    prompts.map((call) => call.body.text),
    ["A turn"],
  );
  assert.deepEqual(
    harness.state.queuedPrompts.map((item) => item.text),
    ["B paused"],
  );
});

test("busy-409 drain timer is bound to its originating session", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-A";
  harness.state.selectionEpoch = 1;
  harness.setApiPost(async (path) => {
    if (path.endsWith("/prompt")) {
      throw {
        status: 409,
        code: "SessionBusy",
        message: "session session-A already has an active turn",
      };
    }
    return {};
  });
  await harness.actions.sendPrompt("A busy");
  harness.state.session = "session-B";
  harness.state.selectionEpoch = 2;
  harness.state.queuedPrompts.push({
    id: "b",
    text: "B queued",
    kind: "follow-up",
    sessionId: "session-B",
  });
  await new Promise((resolve) => setTimeout(resolve, 350));
  const prompts = harness.calls.filter((call) => call.path.endsWith("/prompt"));
  assert.equal(prompts.length, 1);
  assert.equal(prompts[0].body.text, "A busy");
  assert.deepEqual(
    harness.state.queuedPrompts.map((item) => item.text),
    ["A busy", "B queued"],
  );
});

test("Send now steers reliably across a busy-409 race", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-1";
  let rejectBusy;
  let promptAttempts = 0;
  harness.setApiPost(async (path, body) => {
    if (path.endsWith("/prompt")) {
      promptAttempts += 1;
      if (body.text === "busy base" && promptAttempts === 1) {
        return new Promise((_, reject) => {
          rejectBusy = () =>
            reject({
              status: 409,
              code: "SessionBusy",
              message: "session already has an active turn",
            });
        });
      }
      return { stop: "completed" };
    }
    return {};
  });
  const active = harness.actions.sendPrompt("busy base");
  for (let attempt = 0; attempt < 20 && !rejectBusy; attempt += 1) await tick();
  assert.ok(rejectBusy, "busy prompt should be in flight");
  await harness.actions.sendPrompt("queued steer");
  const queuedId = harness.state.queuedPrompts[0]?.id;
  assert.ok(queuedId, "queued steer should have an id");
  await harness.actions.sendQueuedNow(queuedId);
  rejectBusy();
  await active;
  const promptTexts = () =>
    harness.calls
      .filter((call) => call.path.endsWith("/prompt"))
      .map((call) => call.body.text);
  for (let attempt = 0; attempt < 60; attempt += 1) {
    if (promptTexts().includes("queued steer")) break;
    await tick();
  }
  const texts = promptTexts();
  assert.equal(texts[0], "busy base");
  assert.equal(texts[1], "queued steer");
});

test("repo sync failure does not roll back another session selection", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-A";
  harness.state.selectedRepoPath = "/tmp/project/child-a";
  let rejectCwd;
  harness.setApiPost(async (path) => {
    if (path.endsWith("/cwd")) {
      return new Promise((_, reject) => {
        rejectCwd = () =>
          reject({
            status: 400,
            code: "InvalidRequest",
            message: "cwd canonicalize: deleted child repo",
          });
      });
    }
    return {};
  });
  const pending = harness.actions.syncSelectedRepoToDaemon("session-A");
  for (let attempt = 0; attempt < 20 && !rejectCwd; attempt += 1) await tick();
  assert.ok(rejectCwd, "cwd request should be in flight");
  harness.state.session = "session-B";
  harness.state.selectedRepoPath = "/tmp/project/child-b";
  rejectCwd();
  await pending;
  assert.equal(harness.state.selectedRepoPath, "/tmp/project/child-b");
  assert.equal(harness.toasts.includes("repos.selectFailed"), false);
});

test("deferred busy retry resumes when switching back to session A unless stopped", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-A";
  harness.state.selectionEpoch = 1;
  let attemptsA = 0;
  harness.setApiPost(async (path) => {
    if (path.endsWith("/sessions/session-A/prompt")) {
      attemptsA += 1;
      if (attemptsA === 1) {
        throw {
          status: 409,
          code: "SessionBusy",
          message: "session session-A already has an active turn",
        };
      }
      return { stop: "completed" };
    }
    return {};
  });
  await harness.actions.sendPrompt("resume after return");
  assert.equal(attemptsA, 1);
  assert.equal(harness.state.queuedPrompts.length, 1);

  await harness.actions.switchSession("session-B");
  // Let A's initial retry timer fire while B is active.
  await new Promise((resolve) => setTimeout(resolve, 350));
  assert.equal(attemptsA, 1);
  assert.equal(harness.state.queuedPrompts.length, 1);

  await harness.actions.switchSession("session-A");
  await new Promise((resolve) => setTimeout(resolve, 350));
  assert.equal(attemptsA, 2);
  assert.equal(harness.state.queuedPrompts.length, 0);

  // Now verify Stop prevents deferred busy retry from resuming on return.
  const stoppedHarness = createActionsModule();
  stoppedHarness.state.session = "session-A";
  stoppedHarness.state.selectionEpoch = 1;
  let stoppedAttempts = 0;
  stoppedHarness.setApiPost(async (path) => {
    if (path.endsWith("/sessions/session-A/prompt")) {
      stoppedAttempts += 1;
      throw {
        status: 409,
        code: "SessionBusy",
        message: "session session-A already has an active turn",
      };
    }
    return {};
  });
  await stoppedHarness.actions.sendPrompt("do not resume");
  assert.equal(stoppedAttempts, 1);
  await stoppedHarness.actions.stopTurn();
  await stoppedHarness.actions.switchSession("session-B");
  await stoppedHarness.actions.switchSession("session-A");
  await new Promise((resolve) => setTimeout(resolve, 350));
  assert.equal(stoppedAttempts, 1);
  assert.equal(stoppedHarness.state.queuedPrompts.length, 1);
});

test("explicit Send now after Stop rearms steer dispatch before turn settles", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-1";
  let resolveBase;
  let cancelCalls = 0;
  const promptTexts = [];
  harness.setApiPost(async (path, body) => {
    if (path.endsWith("/cancel")) {
      cancelCalls += 1;
      return {};
    }
    if (path.endsWith("/prompt")) {
      promptTexts.push(body.text);
      if (body.text === "base turn") {
        return new Promise((resolve) => {
          resolveBase = () => resolve({ stop: "cancelled" });
        });
      }
      return { stop: "completed" };
    }
    return {};
  });
  const active = harness.actions.sendPrompt("base turn");
  for (let attempt = 0; attempt < 20 && !resolveBase; attempt += 1) await tick();
  assert.ok(resolveBase, "base turn should be in flight");
  await harness.actions.sendPrompt("steer me");
  const queuedId = harness.state.queuedPrompts[0]?.id;
  assert.ok(queuedId, "steer prompt should be queued");
  await harness.actions.sendQueuedNow(queuedId);
  assert.equal(cancelCalls, 1);
  await harness.actions.stopTurn();
  assert.equal(cancelCalls, 2);
  await harness.actions.sendQueuedNow(queuedId);
  assert.equal(cancelCalls, 3);
  resolveBase();
  await active;
  for (let attempt = 0; attempt < 60; attempt += 1) {
    if (promptTexts.includes("steer me")) break;
    await tick();
  }
  assert.deepEqual(promptTexts, ["base turn", "steer me"]);
});

test("manual Send now retires rearmed busy retry so a paused turn keeps follow-ups queued", async () => {
  const harness = createActionsModule();
  harness.state.session = "session-A";
  harness.state.selectionEpoch = 1;
  let attemptsA = 0;
  let resolveManual;
  harness.setApiPost(async (path, body) => {
    if (path.endsWith("/sessions/session-A/prompt")) {
      attemptsA += 1;
      if (attemptsA === 1) {
        throw {
          status: 409,
          code: "SessionBusy",
          message: "session session-A already has an active turn",
        };
      }
      if (body.text === "manual takeover") {
        return new Promise((resolve) => {
          resolveManual = () => resolve({ stop: "paused" });
        });
      }
      return { stop: "completed" };
    }
    return {};
  });
  await harness.actions.sendPrompt("manual takeover");
  assert.equal(attemptsA, 1);
  assert.equal(harness.state.queuedPrompts.length, 1);

  await harness.actions.switchSession("session-B");
  await new Promise((resolve) => setTimeout(resolve, 350));
  assert.equal(attemptsA, 1);

  await harness.actions.switchSession("session-A");
  const queuedId = harness.state.queuedPrompts[0]?.id;
  assert.ok(queuedId, "queued prompt should exist on return to A");
  const manual = harness.actions.sendQueuedNow(queuedId);
  for (let attempt = 0; attempt < 20 && !resolveManual; attempt += 1) await tick();
  assert.ok(resolveManual, "manual send should be in flight");

  await harness.actions.sendPrompt("stay paused follow-up");
  assert.deepEqual(
    harness.state.queuedPrompts.map((item) => item.text),
    ["stay paused follow-up"],
  );
  resolveManual();
  await manual;
  await new Promise((resolve) => setTimeout(resolve, 350));
  assert.equal(attemptsA, 2);
  assert.deepEqual(
    harness.state.queuedPrompts.map((item) => item.text),
    ["stay paused follow-up"],
  );
});
