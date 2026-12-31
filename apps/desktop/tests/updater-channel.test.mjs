// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Desktop update-channel settings must accept the canonical preview value and
// the legacy rc alias without reverting either to stable.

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
      const names = /\{([^}]+)\}/.exec(statement)?.[1] ?? "";
      const bound = names
        .split(",")
        .map((part) => part.trim().split(/\s+as\s+/).pop()?.trim())
        .filter(Boolean)
        .join(", ");
      if (!(spec in stubs)) return "";
      return `const { ${bound} } = globalThis.__updaterChannelStubs[${JSON.stringify(spec)}];`;
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const body = `"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`;
  const factory = new Function(body);
  const previous = globalThis.__updaterChannelStubs;
  globalThis.__updaterChannelStubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__updaterChannelStubs = previous;
  }
}

test("preview and rc update channels round-trip through desktop settings", async () => {
  const state = {
    updateChannel: "stable",
    cwd: "/workspace/project",
    daemonOnline: true,
    updateCheckEnabled: true,
    updateAutoDownload: true,
  };
  const patches = [];
  let daemonChannel = "preview";
  const actions = loadTsModule("src/state/actions-settings.ts", {
    "../api/client": {
      apiGet: async () => ({ update_channel: daemonChannel }),
      apiPatch: async (_url, patch) => {
        patches.push(patch);
        return { ok: true };
      },
      apiPost: async () => ({}),
      applyUpdateAndRestart: async () => {},
      isTauri: false,
    },
    "../i18n": {
      isLocale: () => false,
      LOCALE_OPTIONS: [],
      t: (key) => key,
    },
    "../lib/themes": { THEME_OPTIONS: [] },
    "./store": {
      pickReadyChatModel: () => {},
      persistLocale: () => {},
      setBaseModel: () => {},
      state,
    },
    "./actions-context": {
      el: () => null,
      hooks: {},
      syncWindowTitle: () => {},
    },
  });

  await actions.syncSettingsFromDaemon();
  assert.equal(state.updateChannel, "preview");

  assert.equal(await actions.patchSettings({ update_channel: "preview" }), true);
  assert.equal(state.updateChannel, "preview");
  assert.deepEqual(patches.at(-1), { update_channel: "preview" });

  assert.equal(await actions.patchSettings({ update_channel: "rc" }), true);
  assert.equal(state.updateChannel, "rc");
  assert.deepEqual(patches.at(-1), { update_channel: "rc" });

  daemonChannel = "rc";
  await actions.syncSettingsFromDaemon();
  assert.equal(state.updateChannel, "rc");

  daemonChannel = "stable";
  await actions.syncSettingsFromDaemon();
  assert.equal(state.updateChannel, "stable");
});

test("desktop types and update controls accept preview alongside rc", () => {
  assert.match(readSrc("src/state/types.ts"), /updateChannel: "stable" \| "preview" \| "rc"/);
  const updaterModal = readSrc("src/components/updater-modal.ts");
  assert.match(updaterModal, /state\.updateChannel === "preview" \|\| state\.updateChannel === "rc"/);
  assert.match(updaterModal, /raw === "preview" \|\| raw === "rc"/);
  assert.match(readSrc("src/components/shell-events.ts"), /raw === "preview" \|\| raw === "rc"/);
  assert.match(readSrc("src/components/inspector-and-admin.ts"), /raw === "preview" \|\| raw === "rc"/);
});
