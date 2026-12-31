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
    .replace(/export\s*\{[^}]*\}(?:\s*from\s*["'][^"']+["'])?;?/g, "");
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

const contracts = loadTsModule("src/lib/vertical-contracts.ts");

function makeStorage() {
  const values = new Map();
  return {
    getItem: (key) => (values.has(key) ? values.get(key) : null),
    setItem: (key, value) => values.set(key, String(value)),
    removeItem: (key) => values.delete(key),
  };
}

function createHarness({ onGet, onPost, onPut } = {}) {
  const calls = [];
  const gets = [];
  const puts = [];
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
    verticalStatusPills: [],
    verticalStatusPillsError: "",
    verticalSettings: [],
    verticalSettingsError: "",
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
      apiGet: async (path) => {
        gets.push(path);
        return onGet ? onGet(path) : {};
      },
      apiPost: async (path, body) => {
        calls.push({ path, body });
        if (onPost) return onPost(path, body);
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
      apiPut: async (path, body) => {
        puts.push({ path, body });
        return onPut ? onPut(path, body) : {};
      },
      apiDelete: async () => ({}),
    },
    "../lib/vertical-contracts": contracts,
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
  return { api, state, calls, gets, puts, toasts, pack };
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


test("vertical status pills load, validate, and fail closed on malformed payloads", async () => {
  const { api, state, gets } = createHarness({
    onGet: (path) => {
      if (path.startsWith("/api/v1/verticals/fmath/status-pills")) {
        return {
          status_pills: [
            { id: "health", label: "Health", tone: "ok", ok: true, text: "healthy" },
            { id: "broken", label: "Broken", tone: "danger", ok: false, text: null, error: "bad json" },
          ],
        };
      }
      if (path === "/api/v1/verticals/fmath/settings") {
        return { settings: [] };
      }
      return {};
    },
  });
  state.activeVertical = { id: "fmath", plugin: "fmath" };

  await api.loadVerticalStatusPills();
  assert.deepEqual(gets, [
    "/api/v1/verticals/fmath/status-pills?cwd=%2Fworkspace%2Fproject",
  ]);
  assert.equal(state.verticalStatusPills.length, 2);
  assert.equal(state.verticalStatusPills[0].text, "healthy");
  assert.equal(state.verticalStatusPills[1].error, "bad json");
  assert.equal(state.verticalStatusPillsError, "");

  const { api: badApi, state: badState } = createHarness({
    onGet: () => ({ status_pills: [{ id: "bad", label: "Bad", ok: "yes" }] }),
  });
  badState.activeVertical = { id: "fmath", plugin: "fmath" };
  await badApi.loadVerticalStatusPills();
  assert.deepEqual(badState.verticalStatusPills, []);
  assert.match(badState.verticalStatusPillsError, /ok must be a boolean/);
});

test("vertical settings load and save validated payloads through the daemon", async () => {
  const settingsPayload = {
    settings: [
      { key: "endpoint", label: "Endpoint", kind: "string", value: "https://example.test", persisted: false, options: [] },
      { key: "retries", label: "Retries", kind: "number", value: 2, persisted: true, options: [], min: 0, max: 5 },
      { key: "enabled", label: "Enabled", kind: "bool", value: false, persisted: false, options: [] },
      { key: "mode", label: "Mode", kind: "enum", value: "safe", persisted: false, options: ["fast", "safe"] },
    ],
  };
  const { api, state, puts, toasts } = createHarness({
    onGet: (path) => {
      if (path === "/api/v1/verticals/fmath/settings") return settingsPayload;
      if (path.startsWith("/api/v1/verticals/fmath/status-pills")) return { status_pills: [] };
      return {};
    },
    onPut: () => ({ ...settingsPayload, settings: settingsPayload.settings.map((entry) => ({ ...entry, persisted: true })) }),
  });
  state.activeVertical = { id: "fmath", plugin: "fmath" };

  await api.loadVerticalSettings();
  assert.equal(state.verticalSettings.length, 4);
  assert.equal(state.verticalSettings[1].value, 2);
  assert.equal(state.verticalSettingsError, "");

  const ok = await api.saveVerticalSettings({ retries: 4, enabled: true, mode: "fast" });
  assert.equal(ok, true);
  assert.equal(puts.length, 1);
  assert.equal(puts[0].path, "/api/v1/verticals/fmath/settings");
  assert.deepEqual(puts[0].body, { values: { retries: 4, enabled: true, mode: "fast" } });
  assert.equal(state.verticalSettings[1].persisted, true);
  assert.ok(toasts.includes("vertical.settingsSaved"));

  const { api: failApi, state: failState, toasts: failToasts } = createHarness({
    onPut: () => {
      throw new Error("daemon offline");
    },
  });
  failState.activeVertical = { id: "fmath", plugin: "fmath" };
  const failed = await failApi.saveVerticalSettings({ retries: 4 });
  assert.equal(failed, false);
  assert.match(failToasts[0], /vertical.settingsFailed/);
});

test("mode-backed guided actions activate the session vertical mode", async () => {
  const { api, state, calls } = createHarness();
  state.activeVertical = { id: "fmath", plugin: "fmath", modes: state.verticalPacks[0].modes };
  const ok = await api.runVerticalGuidedAction({
    panelId: "actions",
    actionId: "prove",
    command: "/prove",
    fields: {},
  });
  assert.equal(ok, true);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].path, "/api/v1/sessions/session-1/vertical");
  assert.deepEqual(calls[0].body, { slash_command: "/prove" });
  assert.equal(state.activeVerticalMode.id, "prove");
});

test("vertical guided actions validate fields and execute through the plugin endpoint", async () => {
  const { api, state, calls, gets, toasts } = createHarness({
    onGet: (path) => {
      if (path.startsWith("/api/v1/verticals/fmath/status-pills")) return { status_pills: [] };
      if (path === "/api/v1/verticals/fmath/settings") return { settings: [] };
      return {};
    },
    onPost: () => ({ ok: true, output: "ran guided action" }),
  });
  state.activeVertical = { id: "fmath", plugin: "fmath" };

  const fields = contracts.parseGuidedActionFields([
    { key: "target", label: "Target", kind: "string", required: true, min_length: 2, max_length: 12 },
    { key: "mode", label: "Mode", kind: "enum", options: ["fast", "safe"], default: "safe" },
    { key: "count", label: "Count", kind: "number", min: 0, max: 5 },
    { key: "dry_run", label: "Dry run", kind: "bool" },
  ]);
  const built = contracts.buildGuidedFieldsPayload(fields, {
    target: "main.rs",
    mode: "fast",
    count: "3",
    dry_run: true,
  });
  assert.equal(built.ok, true);
  assert.deepEqual(built.values, { target: "main.rs", mode: "fast", count: 3, dry_run: true });

  const invalid = contracts.buildGuidedFieldsPayload(fields, { target: "x", mode: "slow", count: "9" });
  assert.equal(invalid.ok, false);
  assert.match(invalid.error, /at least 2 characters/);

  const ok = await api.runVerticalGuidedAction({
    panelId: "actions",
    actionId: "run",
    command: "run",
    fields: built.values,
  });
  assert.equal(ok, true);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].path, "/api/v1/plugins/fmath/execute");
  assert.deepEqual(calls[0].body, {
    command: "run",
    action: "run",
    fields: { target: "main.rs", mode: "fast", count: 3, dry_run: true },
    cwd: "/workspace/project",
    vertical: "fmath",
    panel: "actions",
  });
  assert.equal(state.messages.length, 1);
  assert.match(state.messages[0].text, /run · fmath\nran guided action/);
  assert.ok(toasts.includes("vertical.panelActionOk"));
  assert.ok(gets.some((path) => path.startsWith("/api/v1/verticals/fmath/status-pills")));
  assert.ok(gets.includes("/api/v1/verticals/fmath/settings"));
});

test("declarative validators reject oversized and malformed payloads", () => {
  assert.throws(
    () => contracts.parseStatusPillsPayload({ status_pills: new Array(13).fill({ id: "x", label: "X", ok: true, text: "y" }) }),
    /exceeds 12 entries/,
  );
  assert.throws(
    () => contracts.parseStatusPillsPayload({ status_pills: [{ id: "x", label: "X", tone: "evil", ok: true, text: "y" }] }),
    /tone is invalid/,
  );
  assert.throws(
    () => contracts.parsePackSettingsPayload({
      settings: [{ key: "mode", label: "Mode", kind: "enum", value: "other", options: ["fast", "safe"] }],
    }),
    /not a declared option/,
  );
  assert.throws(
    () => contracts.parseGuidedActionFields([{ key: "mode", label: "Mode", kind: "enum" }]),
    /options must not be empty/,
  );
  const badSetting = contracts.buildSettingsValuesPayload(
    contracts.parsePackSettingsPayload({ settings: [{ key: "retries", label: "Retries", kind: "number", value: 1, options: [], min: 0, max: 5 }] }),
    { retries: "9" },
  );
  assert.equal(badSetting.ok, false);
  assert.match(badSetting.error, /must be at most 5/);
});

function loadVerticalPanelsModule(activePack) {
  const t = (key, params = {}) => {
    const suffix = Object.entries(params)
      .map(([name, value]) => `${name}=${value}`)
      .join(",");
    return suffix ? `${key}(${suffix})` : key;
  };
  return loadTsModule("src/components/vertical-panels.ts", {
    "../i18n": { t },
    "../lib/format": { escapeHtml },
    "../lib/vertical-contracts": contracts,
    "../state/store": { state: { activeVertical: activePack, verticalPanelData: {} } },
  });
}

function escapeHtml(value) {
  return String(value ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

test("panels render escaped status pills, settings forms, and guided action fields", () => {
  const pack = {
    id: "fmath",
    plugin: "fmath",
    display_name: "fMath",
    panels: [
      {
        id: "actions",
        title: "Actions",
        kind: "action_bar",
        slot: "inspector",
        actions: [
          {
            id: "run",
            label: "Run <script>",
            command: "run",
            fields: [
              { key: "target", label: "Target", kind: "string", required: true, max_length: 20 },
              { key: "mode", label: "Mode", kind: "enum", options: ["fast", "safe"], default: "safe" },
            ],
          },
        ],
      },
    ],
  };
  const panels = loadVerticalPanelsModule(pack);

  const pills = panels.renderStatusPillsMarkup([
    { id: "health", label: "Health", tone: "ok", ok: true, text: "healthy" },
    { id: "broken", label: "Broken", tone: "danger", ok: false, text: null, error: "<bad>" },
  ]);
  assert.match(pills, /class="vertical-status-pill tone-ok"/);
  assert.match(pills, /data-vertical-status-pill="health"/);
  assert.match(pills, /<strong>healthy<\/strong>/);
  assert.match(pills, /tone-danger vertical-status-pill-failed/);
  assert.match(pills, /&lt;bad&gt;/);
  assert.doesNotMatch(pills, /<bad>/);
  assert.match(
    panels.renderStatusPillsMarkup({ status_pills: [{ id: "bad", label: "Bad", ok: "yes" }] }),
    /vertical\.statusPillsInvalid/,
  );
  assert.match(
    panels.renderStatusPillsMarkup([], "payload too large"),
    /vertical-status-pills-error[^>]*>payload too large/,
  );

  const settings = panels.renderSettingsFormMarkup(pack, [
    { key: "endpoint", label: "Endpoint", kind: "string", value: "https://example.test", persisted: true, options: [] },
    { key: "retries", label: "Retries", kind: "number", value: 2, persisted: false, options: [], min: 0, max: 5 },
    { key: "enabled", label: "Enabled", kind: "bool", value: true, persisted: false, options: [] },
    { key: "mode", label: "Mode", kind: "enum", value: "safe", persisted: false, options: ["fast", "safe"] },
  ]);
  assert.match(settings, /data-vertical-settings-form="1"/);
  assert.match(settings, /data-vertical-target="fmath"/);
  assert.match(settings, /name="endpoint"/);
  assert.match(settings, /type="checkbox" [^>]*checked/);
  assert.match(settings, /<option value="safe" selected>safe<\/option>/);
  assert.match(
    panels.renderSettingsFormMarkup(pack, [{ key: "bad key", label: "Bad", kind: "string" }]),
    /vertical\.settingsInvalid/,
  );

  const panelHtml = panels.renderPanelSlot("inspector");
  assert.match(panelHtml, /data-vertical-action-form="1"/);
  assert.match(panelHtml, /data-vertical-action="run"/);
  assert.match(panelHtml, /data-vertical-command="run"/);
  assert.match(panelHtml, /data-vertical-field="target"/);
  assert.match(panelHtml, /data-vertical-field="mode"/);
  assert.match(panelHtml, /Run &lt;script&gt;/);

  const malformedPack = {
    ...pack,
    panels: [{ ...pack.panels[0], actions: [{ id: "bad", label: "Bad", command: "run", fields: [{ key: "mode", label: "Mode", kind: "enum" }] }] }],
  };
  const malformed = loadVerticalPanelsModule(malformedPack).renderPanelSlot("inspector");
  assert.match(malformed, /vertical-panel-error/);
  assert.match(malformed, /vertical\.invalidActionFields/);
});

test("loadSessionVertical fetches panels, status pills, and settings together", async () => {
  const { api, state, gets, pack } = createHarness({
    onGet: (path) => {
      if (path === "/api/v1/sessions/session-1/vertical") {
        return { vertical: pack, mode: null, permission_mode: "ask" };
      }
      if (path.startsWith("/api/v1/verticals/fmath/status-pills")) return { status_pills: [] };
      if (path === "/api/v1/verticals/fmath/settings") return { settings: [] };
      return { data: {} };
    },
  });
  await api.loadSessionVertical("session-1");
  assert.ok(gets.includes("/api/v1/sessions/session-1/vertical"));
  assert.ok(gets.some((path) => path.startsWith("/api/v1/verticals/fmath/status-pills")));
  assert.ok(gets.includes("/api/v1/verticals/fmath/settings"));
  assert.equal(state.activeVertical?.id, "fmath");
});

test("vertical inspector and topbar mount status pills and settings markup", () => {
  const inspector = readSrc("src/components/inspector-and-admin.ts");
  const chrome = readSrc("src/components/shell-chrome.ts");
  const html = readSrc("index.html");
  const css = readSrc("src/styles/vertical.css");
  assert.match(inspector, /renderStatusPillsMarkup\(state\.verticalStatusPills, state\.verticalStatusPillsError\)/);
  assert.match(inspector, /renderSettingsFormMarkup\(pack, state\.verticalSettings, state\.verticalSettingsError\)/);
  assert.match(chrome, /#vertical-status-pills/);
  assert.match(chrome, /renderStatusPillsMarkup\(state\.verticalStatusPills, state\.verticalStatusPillsError\)/);
  assert.match(html, /id="vertical-status-pills"/);
  for (const selector of [
    ".vertical-status-pills",
    ".vertical-status-pill",
    ".vertical-settings-form",
    ".vertical-action-form",
  ]) {
    assert.ok(css.includes(selector), `vertical.css must define ${selector}`);
  }
});

test("vertical shell events load pills/settings and dispatch vertical forms", () => {
  const events = readSrc("src/components/shell-events.ts");
  assert.match(events, /panel === "vertical"[\s\S]{0,160}loadVerticalPanels\(\), loadVerticalStatusPills\(\), loadVerticalSettings\(\)/);
  assert.match(events, /data-vertical-settings-form/);
  assert.match(events, /saveVerticalSettings\(/);
  assert.match(events, /data-vertical-action-form/);
  assert.match(events, /runVerticalGuidedAction\(\{/);
  assert.match(events, /Promise\.all\(\[loadVerticalPanels\(\), loadVerticalStatusPills\(\)\]\)/);
});

test("every referenced vertical i18n key exists in en, tr, and fa with matching placeholders", () => {
  const sources = [
    "src/components/vertical-panels.ts",
    "src/state/actions-vertical.ts",
    "src/components/inspector-and-admin.ts",
    "src/components/shell-events.ts",
  ];
  const keys = new Set();
  for (const rel of sources) {
    const source = readSrc(rel);
    for (const match of source.matchAll(/t\("(vertical\.[A-Za-z0-9_]+)"/g)) {
      keys.add(match[1]);
    }
  }
  const en = JSON.parse(readSrc("src/i18n/en.json"));
  const tr = JSON.parse(readSrc("src/i18n/tr.json"));
  const fa = JSON.parse(readSrc("src/i18n/fa.json"));
  const placeholders = (value) =>
    [...String(value).matchAll(/\{([^{}]+)\}/g)].map((match) => match[1]).sort();
  for (const key of keys) {
    for (const [locale, dictionary] of [["en", en], ["tr", tr], ["fa", fa]]) {
      assert.ok(dictionary[key]?.trim(), `${locale} missing ${key}`);
    }
    assert.deepEqual(placeholders(tr[key]), placeholders(en[key]), `tr placeholder mismatch for ${key}`);
    assert.deepEqual(placeholders(fa[key]), placeholders(en[key]), `fa placeholder mismatch for ${key}`);
  }
});

test("guided form clicks never dispatch the raw command action", () => {
  const calls = [];
  const events = loadTsModule("src/components/shell-events.ts", {
    "../state/actions": {
      runVerticalPanelAction: (command, args) => {
        calls.push({ command, args });
      },
    },
  });
  const listeners = {};
  const container = {
    addEventListener: (type, listener) => {
      listeners[type] = listener;
    },
  };
  events.bindVerticalContainer(container);
  const guidedForm = {
    dataset: { verticalCommand: "run", verticalActionForm: "1" },
    closest(selector) {
      return selector === "[data-vertical-action-form]" ? this : null;
    },
  };
  const guidedInput = {
    closest(selector) {
      if (selector === "button[data-vertical-command]") return null;
      if (selector === "[data-vertical-action-form]") return guidedForm;
      return null;
    },
  };
  listeners.click({ target: guidedInput });
  assert.deepEqual(calls, [], "clicking a guided input must not run the form command");

  const guidedSubmit = {
    closest(selector) {
      if (selector === "button[data-vertical-command]") return guidedForm;
      if (selector === "[data-vertical-action-form]") return guidedForm;
      return null;
    },
  };
  listeners.click({ target: guidedSubmit });
  assert.deepEqual(calls, [], "clicks inside a guided form must be ignored");

  const actionButton = {
    dataset: { verticalCommand: "run", verticalArgs: '["--fast"]' },
    closest(selector) {
      return selector === "button[data-vertical-command]" ? this : null;
    },
  };
  listeners.click({ target: actionButton });
  assert.deepEqual(calls, [{ command: "run", args: ["--fast"] }]);
});

test("string settings and guided defaults honor declared limits up to the daemon ceiling", () => {
  const longText = "a".repeat(200);
  const settings = contracts.parsePackSettingsPayload({
    settings: [
      {
        key: "endpoint",
        label: "Endpoint",
        kind: "string",
        value: longText,
        options: [],
        min_length: 3,
        max_length: 256,
      },
    ],
  });
  assert.equal(settings[0].value, longText);
  assert.throws(
    () =>
      contracts.parsePackSettingsPayload({
        settings: [
          { key: "short", label: "Short", kind: "string", value: longText, options: [], max_length: 64 },
        ],
      }),
    /at most 64 characters/,
  );
  assert.throws(
    () =>
      contracts.parsePackSettingsPayload({
        settings: [
          { key: "huge", label: "Huge", kind: "string", value: "a".repeat(8193), options: [] },
        ],
      }),
    /exceeds 8192 bytes/,
  );
  const fields = contracts.parseGuidedActionFields([
    { key: "target", label: "Target", kind: "string", default: longText, min_length: 2, max_length: 256 },
  ]);
  assert.equal(fields[0].defaultValue, longText);
  assert.throws(
    () =>
      contracts.parseGuidedActionFields([
        { key: "target", label: "Target", kind: "string", default: longText, max_length: 64 },
      ]),
    /at most 64 characters/,
  );
  assert.throws(
    () =>
      contracts.parseGuidedActionFields([
        { key: "mode", label: "Mode", kind: "enum", options: ["fast", "safe"], default: "slow" },
      ]),
    /not a declared option/,
  );
});

test("apiPut uses the native PUT bridge under Tauri", async () => {
  const calls = { put: [], post: [] };
  const previousWindow = globalThis.window;
  globalThis.window = { __TAURI_INTERNALS__: {} };
  try {
    const client = loadTsModule("src/api/client.ts", {
      "@tauri-apps/api/core": { Channel: class {} },
      "../bindings": {
        commands: {
          daemonPut: async (path, body) => {
            calls.put.push({ path, body });
            return { status: "ok", data: JSON.stringify({ saved: true }) };
          },
          daemonPost: async (path, body) => {
            calls.post.push({ path, body });
            return { status: "error", error: "wrong method" };
          },
        },
      },
    });
    const result = await client.apiPut("/api/v1/verticals/fmath/settings", { values: { retries: 3 } });
    assert.deepEqual(result, { saved: true });
    assert.deepEqual(calls.put, [
      { path: "/api/v1/verticals/fmath/settings", body: '{"values":{"retries":3}}' },
    ]);
    assert.deepEqual(calls.post, []);
  } finally {
    globalThis.window = previousWindow;
  }
});

test("guided vertical form submit ignores re-entrant submits while pending", async () => {
  let release;
  const pending = new Promise((resolve) => {
    release = resolve;
  });
  const runs = [];
  const events = loadTsModule("src/components/shell-events.ts", {
    "./shell-chrome": { toast: () => {} },
    "../state/store": { state: { verticalSettings: [], verticalPanels: [] } },
    "../i18n": { t: (key) => key },
    "./vertical-panels": {
      parsePackSettingsPayload: contracts.parsePackSettingsPayload,
      buildSettingsValuesPayload: contracts.buildSettingsValuesPayload,
      buildGuidedFieldsPayload: contracts.buildGuidedFieldsPayload,
      collectVerticalFormValues: () => ({}),
      inferVerticalActionFields: () => [],
    },
    "../state/actions": {
      runVerticalGuidedAction: async (payload) => {
        runs.push(payload);
        await pending;
        return true;
      },
    },
  });
  const listeners = {};
  events.bindVerticalContainer({
    addEventListener: (type, listener) => {
      listeners[type] = listener;
    },
  });
  const submit = { disabled: false };
  const form = {
    dataset: { verticalAction: "run", verticalCommand: "run", verticalPanel: "actions" },
    matches: (selector) => selector.includes("data-vertical-action-form"),
    closest: (selector) => (selector === "[data-vertical-action-form]" ? form : null),
    querySelector: (selector) => (selector === 'button[type="submit"]' ? submit : null),
  };
  const event = { preventDefault() {}, target: form };
  const first = listeners.submit(event);
  assert.equal(runs.length, 1);
  assert.equal(submit.disabled, true);
  const second = listeners.submit(event);
  assert.equal(runs.length, 1, "pending submit must be ignored");
  assert.equal(submit.disabled, true);
  release();
  await Promise.all([first, second]);
  assert.equal(submit.disabled, false, "submit button must be re-enabled");
  await listeners.submit(event);
  assert.equal(runs.length, 2, "guard must release after completion");
  assert.equal(submit.disabled, false);
});

test("guided string fields preserve explicit empty strings when constraints allow", () => {
  const fields = contracts.parseGuidedActionFields([
    { key: "note", label: "Note", kind: "string" },
    { key: "tag", label: "Tag", kind: "string", min_length: 0, max_length: 16 },
    { key: "strict", label: "Strict", kind: "string", min_length: 1 },
  ]);
  const built = contracts.buildGuidedFieldsPayload(fields, { note: "", tag: "" });
  assert.equal(built.ok, true);
  assert.deepEqual(built.values, { note: "", tag: "" });
  assert.equal(Object.prototype.hasOwnProperty.call(built.values, "strict"), false);

  const optionalBounded = contracts.buildGuidedFieldsPayload(fields, { strict: "" });
  assert.equal(optionalBounded.ok, true);
  assert.equal(Object.prototype.hasOwnProperty.call(optionalBounded.values, "strict"), false);

  const required = contracts.parseGuidedActionFields([
    { key: "req", label: "Req", kind: "string", required: true },
    { key: "bounded", label: "Bounded", kind: "string", required: true, min_length: 2, max_length: 8 },
  ]);
  const emptyRequired = contracts.buildGuidedFieldsPayload(required, { req: "" });
  assert.equal(emptyRequired.ok, false);
  assert.match(emptyRequired.error, /missing required field/);
  const emptyBoundedRequired = contracts.buildGuidedFieldsPayload(required, { req: "ok", bounded: "" });
  assert.equal(emptyBoundedRequired.ok, false);
  assert.match(emptyBoundedRequired.error, /missing required field `bounded`/);
});

test("guided form inference preserves required flag and field bounds", () => {
  const pack = {
    id: "fmath",
    plugin: "fmath",
    display_name: "fMath",
    panels: [
      {
        id: "form",
        title: "Form",
        kind: "form",
        slot: "inspector",
        actions: [
          {
            id: "run",
            label: "Run",
            command: "run",
            fields: [
              {
                key: "target",
                label: "Target",
                kind: "string",
                required: true,
                min_length: 2,
                max_length: 12,
              },
              { key: "retries", label: "Retries", kind: "number", min: 0, max: 5 },
              { key: "note", label: "Note", kind: "string", required: false, min_length: 3 },
            ],
          },
        ],
      },
    ],
  };
  const panels = loadVerticalPanelsModule(pack);
  const html = panels.renderPanelSlot("inspector");
  assert.match(html, /data-vertical-field="target"[^>]*data-required="true"/);
  assert.match(html, /data-vertical-field="target"[^>]*data-min-length="2"/);
  assert.match(html, /data-vertical-field="target"[^>]*data-max-length="12"/);
  assert.match(html, /data-vertical-field="retries"[^>]*data-min="0"/);
  assert.match(html, /data-vertical-field="retries"[^>]*data-max="5"/);
  assert.match(html, /data-vertical-field="note"[^>]*data-min-length="3"/);
  assert.doesNotMatch(html, /data-vertical-field="note"[^>]*data-required="true"/);

  const makeControl = (key, kind, attrs) => ({
    tagName: kind === "number" ? "INPUT" : "INPUT",
    getAttribute: (name) => {
      if (name === "data-vertical-field") return key;
      if (name === "data-kind") return kind;
      return attrs[name] ?? null;
    },
    querySelectorAll: () => [],
  });
  const form = {
    querySelectorAll: (selector) =>
      selector === "[data-vertical-field]"
        ? [
            makeControl("target", "string", {
              "data-required": "true",
              "data-min-length": "2",
              "data-max-length": "12",
            }),
            makeControl("retries", "number", { "data-min": "0", "data-max": "5" }),
            makeControl("note", "string", { "data-min-length": "3" }),
          ]
        : [],
  };
  const inferred = panels.inferVerticalActionFields(form);
  assert.equal(inferred.length, 3);
  assert.equal(inferred[0].required, true);
  assert.equal(inferred[0].minLength, 2);
  assert.equal(inferred[0].maxLength, 12);
  assert.equal(inferred[1].min, 0);
  assert.equal(inferred[1].max, 5);
  assert.equal(inferred[2].required, false);
  assert.equal(inferred[2].minLength, 3);

  const blankRequired = contracts.buildGuidedFieldsPayload(inferred, {
    target: "",
    retries: "2",
    note: "",
  });
  assert.equal(blankRequired.ok, false);
  assert.match(blankRequired.error, /missing required field `target`/);
  const optionalBlank = contracts.buildGuidedFieldsPayload(inferred, {
    target: "ok",
    retries: "2",
    note: "",
  });
  assert.equal(optionalBlank.ok, true);
  assert.deepEqual(optionalBlank.values, { target: "ok", retries: 2 });
  const outOfRange = contracts.buildGuidedFieldsPayload(inferred, {
    target: "ok",
    retries: "9",
    note: "",
  });
  assert.equal(outOfRange.ok, false);
  assert.match(outOfRange.error, /must be at most 5/);
});

test("vertical inspector tab stays visible for settings without inspector panels", () => {
  const shared = {
    activeVertical: { id: "fmath", display_name: "fMath" },
    verticalSettings: [{ key: "endpoint", label: "Endpoint", kind: "string", value: "x", persisted: false, options: [] }],
    verticalSettingsError: "",
  };
  let panels = [];
  const findExisting = [];
  const fakeDocument = {
    querySelector: (selector) => (selector === "#inspector-tabs" ? tabs : null),
    createElement: () => ({
      dataset: {},
      attributes: {},
      setAttribute(name, value) {
        this.attributes[name] = value;
      },
    }),
  };
  const tabs = {
    children: [],
    querySelector: (selector) => {
      if (selector === "[data-vertical-inspector-tab]") return findExisting[0] ?? null;
      if (selector === "[data-panel='notes']") return null;
      return null;
    },
    insertBefore(button) {
      this.children.push(button);
      findExisting[0] = button;
    },
  };
  const previousDocument = globalThis.document;
  globalThis.document = fakeDocument;
  try {
    const inspector = loadTsModule("src/components/inspector-and-admin.ts", {
      "../state/store": { state: shared },
      "./vertical-panels": {
        activeVerticalPanels: () => panels,
        renderPanelSlot: () => "",
        renderSettingsFormMarkup: () => "",
        renderStatusPillsMarkup: () => "",
      },
    });
    inspector.syncVerticalInspectorTabs();
    assert.equal(tabs.children.length, 1);
    assert.equal(tabs.children[0].dataset.panel, "vertical");
    assert.equal(tabs.children[0].textContent, "fMath");

    shared.verticalSettings = [];
    shared.verticalSettingsError = "invalid settings payload";
    inspector.syncVerticalInspectorTabs();
    assert.equal(tabs.children.length, 1, "settings error must keep the vertical tab");

    shared.verticalSettingsError = "";
    const removed = [];
    findExisting[0] = { remove: () => removed.push(true) };
    tabs.children = [];
    inspector.syncVerticalInspectorTabs();
    assert.equal(removed.length, 1, "tab must be removed without panels or settings");
    findExisting[0] = null;

    panels = [{ id: "actions", slot: "inspector" }];
    shared.verticalSettings = [];
    shared.verticalSettingsError = "";
    inspector.syncVerticalInspectorTabs();
    assert.equal(tabs.children.length, 1, "inspector panels keep the vertical tab");
  } finally {
    globalThis.document = previousDocument;
  }
});

test("vertical form dictionaries preserve __proto__ keys safely", () => {
  const panels = loadVerticalPanelsModule(null);
  const control = {
    tagName: "INPUT",
    value: "payload",
    getAttribute: (name) =>
      name === "data-vertical-field" ? "__proto__" : name === "type" ? "text" : null,
  };
  const form = { querySelectorAll: () => [control] };
  const raw = panels.collectVerticalFormValues(form, "data-vertical-field");
  assert.equal(Object.prototype.hasOwnProperty.call(raw, "__proto__"), true);
  assert.equal(raw["__proto__"], "payload");
  assert.equal(Object.getPrototypeOf(raw), Object.prototype);

  const fields = contracts.parseGuidedActionFields([
    { key: "__proto__", label: "Proto", kind: "string" },
  ]);
  const guided = contracts.buildGuidedFieldsPayload(fields, raw);
  assert.equal(guided.ok, true);
  assert.equal(Object.prototype.hasOwnProperty.call(guided.values, "__proto__"), true);
  assert.equal(guided.values["__proto__"], "payload");
  assert.match(JSON.stringify(guided.values), /"__proto__":"payload"/);

  const settings = contracts.parsePackSettingsPayload({
    settings: [{ key: "__proto__", label: "Proto", kind: "string", value: "x", options: [] }],
  });
  const settingsBuilt = contracts.buildSettingsValuesPayload(settings, raw);
  assert.equal(settingsBuilt.ok, true);
  assert.equal(Object.prototype.hasOwnProperty.call(settingsBuilt.values, "__proto__"), true);
  assert.equal(settingsBuilt.values["__proto__"], "payload");
  assert.match(JSON.stringify(settingsBuilt.values), /"__proto__":"payload"/);
});
