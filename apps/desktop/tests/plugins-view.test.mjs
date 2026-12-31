// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Behavioural tests for plugin cards: workspace plugins show the daemon's
// reason and never expose runtime-only actions the daemon would refuse.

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
      return `const { ${bound} } = globalThis.__pluginsViewStubs[${JSON.stringify(spec)}];`;
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const body = `"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`;
  const factory = new Function(body);
  const previous = globalThis.__pluginsViewStubs;
  globalThis.__pluginsViewStubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__pluginsViewStubs = previous;
  }
}

const EN = JSON.parse(readSrc("src/i18n/en.json"));
function t(key, params) {
  const template = EN[key] ?? String(key);
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (raw, name) =>
    params[name] === undefined ? raw : String(params[name]),
  );
}
const escapeHtml = (value) =>
  String(value)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");

const WORKSPACE_REASON = "workspace plugins are not started yet; install it for the user";

const view = loadTsModule("src/components/plugins-view.ts", {
  "../i18n": { t },
  "../lib/format": { escapeHtml },
});

function cards(html) {
  return [...html.matchAll(/<article class="plugin-card"[\s\S]*?<\/article>/g)].map(
    (match) => match[0],
  );
}

test("workspace plugin cards show the daemon reason and hide the toggle", () => {
  const html = view.renderPluginsSection({
    extensions: {
      plugins: [
        {
          manifest: {
            name: "repo-scoped",
            version: "1.0.0",
            description: "Workspace <only>",
            capabilities: ["commands.register"],
            commands: [{ name: "status", description: "Status", executable: "echo" }],
          },
          path: "/repo/.fcode/plugins/repo-scoped",
          scope: "workspace",
          enabled: false,
          reason: WORKSPACE_REASON,
        },
        {
          manifest: {
            name: "global-one",
            version: "1.2.0",
            description: "Global plugin",
            capabilities: [],
            commands: [{ name: "status", description: "Status", executable: "echo" }],
          },
          path: "~/.config/fcode/plugins/global-one",
          scope: "user",
          enabled: true,
        },
      ],
    },
    pluginsRuntime: {
      snapshot: {
        plugins: [
          {
            name: "runtime-workspace",
            version: "0.1.0",
            description: "Runtime workspace",
            scope: "workspace",
            enabled: false,
            reason: WORKSPACE_REASON,
            capabilities: [],
            commands: [],
          },
        ],
      },
    },
  });

  const workspace = cards(html).find((card) =>
    card.includes('data-plugin-name="repo-scoped"'),
  );
  assert.ok(workspace, "the workspace plugin from extensions must render");
  assert.match(workspace, /Workspace &lt;only&gt;/);
  assert.match(workspace, /class="meta plugin-reason"/);
  assert.ok(workspace.includes(WORKSPACE_REASON), workspace);
  assert.doesNotMatch(
    workspace,
    /data-plugin-toggle/,
    "workspace plugin cards must not expose an Enable or Disable button",
  );
  assert.doesNotMatch(workspace, /data-plugin-reload/);
  assert.doesNotMatch(workspace, /data-plugin-delete/);
  assert.doesNotMatch(workspace, /data-plugin-execute/);

  const runtimeWorkspace = cards(html).find((card) =>
    card.includes('data-plugin-name="runtime-workspace"'),
  );
  assert.ok(runtimeWorkspace, "a runtime-sourced workspace plugin must render");
  assert.ok(runtimeWorkspace.includes(WORKSPACE_REASON), runtimeWorkspace);
  assert.doesNotMatch(runtimeWorkspace, /data-plugin-toggle/);
  assert.doesNotMatch(runtimeWorkspace, /data-plugin-reload/);
  assert.doesNotMatch(runtimeWorkspace, /data-plugin-delete/);
  assert.doesNotMatch(runtimeWorkspace, /data-plugin-execute/);

  const user = cards(html).find((card) => card.includes('data-plugin-name="global-one"'));
  assert.ok(user, "user plugin card renders");
  assert.match(user, /data-plugin-toggle/);
  assert.match(user, /data-plugin-reload/);
  assert.match(user, /data-plugin-delete/);
  assert.match(user, /data-plugin-execute/);
  assert.doesNotMatch(user, /plugin-reason/);
});
