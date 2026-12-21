// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Behavioural tests for the static brand lockup / wordmark and the window
// title composer. The TypeScript sources under test are transpiled in memory
// with the project's own typescript package (no build step, no DOM library):
// `./store` and `../api/client` are stubbed and `workspaceName` comes from
// the real `src/lib/format.ts`.

import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const desktopRoot = new URL("..", import.meta.url);
const readSrc = (rel) => readFileSync(new URL(rel, desktopRoot), "utf8");

// --- Transpile the TS modules under test -----------------------------------
const require = createRequire(new URL("package.json", desktopRoot).href);
const ts = require("typescript");

function installGlobal(name, value) {
  Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
}

function extractExportNames(source) {
  const names = new Set();
  for (const match of source.matchAll(/export\s+(?:function|const|let|class)\s+([A-Za-z_$][\w$]*)/g)) {
    names.add(match[1]);
  }
  for (const match of source.matchAll(/export\s*\{([^}]+)\}/g)) {
    for (const part of match[1].split(",")) {
      const name = part.trim().split(/\s+as\s+/).pop()?.trim();
      if (name) names.add(name);
    }
  }
  return [...names];
}

/**
 * Load a TS module with every static import replaced by bindings pulled from
 * `stubs`, keyed by the exact import specifier (unlisted specifiers are
 * dropped, mirroring tests/markdown-and-chat.test.mjs).
 */
function loadTsModule(rel, stubs = {}) {
  const source = readSrc(rel);
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.ESNext,
    },
    fileName: rel,
  });
  const transformed = outputText
    .replace(/import\s+([^;\n]+?)\s+from\s+["']([^"']+)["'];?/g, (_statement, clause, spec) => {
      if (!(spec in stubs)) return "";
      const source = `globalThis.__titleBrandStubs[${JSON.stringify(spec)}]`;
      const namespace = /^\*\s+as\s+([A-Za-z_$][\w$]*)/.exec(clause.trim());
      if (namespace) return `const ${namespace[1]} = ${source};`;
      const defaultName = /^([A-Za-z_$][\w$]*)\s*(?:,|$)/.exec(clause.trim());
      if (defaultName) return `const ${defaultName[1]} = ${source}.default ?? ${source};`;
      const names = /\{([^}]+)\}/.exec(clause)?.[1] ?? "";
      const bound = names
        .split(",")
        .map((part) => part.trim().split(/\s+as\s+/).pop()?.trim())
        .filter(Boolean)
        .join(", ");
      return `const { ${bound} } = ${source};`;
    })
    .replace(/export\s+(?=(function|const|let|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const body = `"use strict";\n${transformed}\nreturn { ${extractExportNames(source).join(", ")} };`;
  const factory = new Function(body);
  const previous = globalThis.__titleBrandStubs;
  globalThis.__titleBrandStubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__titleBrandStubs = previous;
  }
}

const markdownModule = loadTsModule("src/lib/markdown.ts");
const formatModule = loadTsModule("src/lib/format.ts", {
  "./markdown": {
    escapeHtml: markdownModule.escapeHtml,
    inlineMarkdown: markdownModule.inlineMarkdown,
    renderMarkdown: markdownModule.renderMarkdown,
  },
});

const testState = { title: "new session", cwd: "" };
const contextModule = loadTsModule("src/state/actions-context.ts", {
  "../api/client": { isTauri: () => false },
  "../lib/format": {
    cleanSessionTitle: formatModule.cleanSessionTitle,
    workspaceName: formatModule.workspaceName,
  },
  "./store": { state: testState },
});

const sharedBrandCopy = JSON.parse(readFileSync(new URL("../../../shared/brand-copy.json", import.meta.url), "utf8"));
const brandLockupModule = loadTsModule("src/components/brand-lockup.ts", {
  "../../../../shared/brand-copy.json": { brandCopy: sharedBrandCopy },
});

const { computeWindowTitle } = contextModule;
const { renderBrandLockup } = brandLockupModule;

function titleFor(title, cwd) {
  testState.title = title;
  testState.cwd = cwd;
  return computeWindowTitle();
}

const WEBSITES = "/workspace/sites/Websites";

// --- computeWindowTitle ------------------------------------------------------
test("computeWindowTitle: empty state collapses to the bare product name", () => {
  assert.equal(titleFor("", ""), "fcode");
  assert.equal(titleFor("new session", ""), "fcode");
  assert.equal(titleFor("yeni oturum", ""), "fcode");
});

test("computeWindowTitle: workspace only shows `<workspace> · fcode`", () => {
  assert.equal(titleFor("", WEBSITES), "Websites · fcode");
  assert.equal(titleFor("new session", WEBSITES), "Websites · fcode");
  assert.equal(titleFor("yeni oturum", WEBSITES), "Websites · fcode");
});

test("computeWindowTitle: an fcode workspace never doubles the product name", () => {
  const FCODE_WORKSPACE = "/workspace/fcode";
  assert.equal(titleFor("", FCODE_WORKSPACE), "fcode");
  assert.equal(titleFor("new session", FCODE_WORKSPACE), "fcode");
  assert.equal(titleFor("fcode", FCODE_WORKSPACE), "fcode");
  assert.equal(titleFor("FCODE", FCODE_WORKSPACE), "fcode");
  assert.equal(titleFor("Fix login", FCODE_WORKSPACE), "Fix login · fcode");
});

test("computeWindowTitle: legacy `desktop · ` prefix is stripped, never duplicated", () => {
  assert.equal(titleFor("desktop · Websites", WEBSITES), "Websites · fcode");
  assert.equal(titleFor("desktop·websites", WEBSITES), "websites · fcode");
});

test("computeWindowTitle: raw UUIDs and hex prefixes never reach the title", () => {
  assert.equal(titleFor("01a2842c-", WEBSITES), "Websites · fcode");
  assert.equal(titleFor("01a2842c-1234-5678-9abc-def012345678", WEBSITES), "Websites · fcode");
  assert.equal(titleFor("desktop · 01a2842c-", WEBSITES), "Websites · fcode");
});

test("computeWindowTitle: clean title in workspace gets the full three-part title", () => {
  assert.equal(titleFor("Fix login", WEBSITES), "Fix login · Websites · fcode");
});

test("computeWindowTitle: clean title without a workspace", () => {
  assert.equal(titleFor("Fix login", ""), "Fix login · fcode");
});

test("computeWindowTitle: an explicit title equal to the workspace is preserved without duplication", () => {
  assert.equal(titleFor("websites", WEBSITES), "websites · fcode");
  assert.equal(titleFor("WEBSITES", WEBSITES), "WEBSITES · fcode");
});

test("computeWindowTitle: no output ever repeats `desktop ·` or leaks UUID fragments", () => {
  const samples = [
    ["", ""],
    ["", WEBSITES],
    ["desktop · Websites", WEBSITES],
    ["01a2842c-", WEBSITES],
    ["01a2842c-1234-5678-9abc-def012345678", ""],
    ["Fix login", WEBSITES],
    ["new session", WEBSITES],
  ];
  for (const [title, cwd] of samples) {
    const rendered = titleFor(title, cwd);
    assert.doesNotMatch(rendered, /desktop\s*·/i, `legacy prefix leaked in: ${rendered}`);
    assert.doesNotMatch(rendered, /[0-9a-f]{8}-[0-9a-f]{4}/i, `uuid leaked in: ${rendered}`);
    assert.ok(
      rendered === "fcode" || rendered.endsWith(" · fcode"),
      `title must end with the product suffix: ${rendered}`,
    );
  }
});

test("sessionDisplayTitle hides placeholders but preserves explicit workspace-named titles", () => {
  assert.equal(formatModule.cleanSessionTitle("desktop · Fix login"), "Fix login");
  assert.equal(formatModule.cleanSessionTitle("01a2842c-1234-5678-9abc-def012345678"), "");
  assert.equal(formatModule.cleanSessionTitle("new session"), "");
  assert.equal(formatModule.sessionDisplayTitle("", "/workspace/fcode", "New session"), "New session");
  assert.equal(formatModule.sessionDisplayTitle("fcode", "/workspace/fcode", "New session"), "fcode");
  assert.equal(formatModule.sessionDisplayTitle("Fix login", "/workspace/fcode", "New session"), "Fix login");
});

// --- renderBrandLockup -------------------------------------------------------
test("renderBrandLockup renders the integrated mark and stacked formal/playful wordmark", () => {
  const lockup = renderBrandLockup("fcode");
  assert.match(lockup, /\/fcode-mark\.svg/, "dark integrated mark");
  assert.match(lockup, /\/fcode-mark-light\.svg/, "light integrated mark");
  assert.match(lockup, /id="wordmark"/);
  assert.match(lockup, /role="button"/);
  assert.match(lockup, /aria-pressed="false"/);
  assert.match(lockup, /aria-label="fcode"/);
  assert.match(lockup, /native coding-agent harness/, "tagline present");
  assert.match(lockup, /wordmark-formal[^>]*>fcode</, "resting formal face");
  assert.match(lockup, /wordmark-playful[^>]*>f\*ckcode</, "playful reveal face");
  assert.equal((lockup.match(/id="wordmark"/g) ?? []).length, 1, "one wordmark lockup");
  assert.equal((lockup.match(/<img/g) ?? []).length, 2, "dark + light mark only, no emblems");
});

test("renderBrandLockup has no tool emblem, generic mark, pending bar or f*ccode typo", () => {
  const lockup = renderBrandLockup("fcode");
  for (const banned of [
    "fcode-tool-emblem",
    "f-generic-mark",
    "brand-emblem",
    "f*ccode",
    "f*code",
    "▏",
  ]) {
    assert.ok(!lockup.includes(banned), `lockup must not contain ${banned}`);
  }
});

test("canonical brand mark helper renders square dark/light images without text fallback", () => {
  const { renderBrandMarkMarkup } = brandLockupModule;
  const markup = renderBrandMarkMarkup(52);
  assert.match(markup, /data-brand="product-mark"/);
  assert.match(markup, /data-brand="product-mark-light"/);
  assert.match(markup, /width="52"/);
  assert.match(markup, /height="52"/);
  assert.match(markup, /fcode-mark\.svg/);
  assert.match(markup, /fcode-mark-light\.svg/);
  assert.doesNotMatch(markup, />f</, "must never fall back to a bare letter logo");
});

test("Settings About uses the canonical logo and wordmark, not a text badge", () => {
  const source = readSrc("src/components/settings-view.ts");
  assert.doesNotMatch(source, /class="about-badge"[^>]*>\s*f\s*</);
  assert.match(source, /renderBrandMarkMarkup\(52\)/);
  assert.match(source, /renderWordmarkMarkup\(\)/);
  assert.match(source, /data-wordmark="about"/);
  assert.match(source, /data-license-badge="1"/);
  assert.match(source, /external-icon/);
});

test("cleanSessionTitle strips stray markdown markers from legacy and new titles", () => {
  assert.equal(formatModule.cleanSessionTitle("`Fix store panic`"), "Fix store panic");
  assert.equal(formatModule.cleanSessionTitle("**Task** _one_ ~x~"), "Task one x");
  assert.equal(formatModule.cleanSessionTitle("desktop · `Fix auth`"), "Fix auth");
});

test("shared brand copy defines the wordmark contract without the double-c typo", () => {
  const shared = JSON.parse(readSrc("../../shared/brand-copy.json"));
  assert.deepEqual(shared.wordmark, {
    formal: "fcode",
    playful: "f*ckcode",
    org: "ftooling",
    orgPlayful: "f*cktooling",
  });
  const raw = JSON.stringify(shared);
  assert.ok(!raw.includes("f*ccode"));
  assert.ok(!raw.includes("f*ccotooling"));
});

// --- brand.ts reveal wordmark ------------------------------------------------
test("brand.ts has no morph timer, blinking caret or double-c typo", () => {
  const source = readSrc("src/components/brand.ts");
  for (const banned of ["setInterval", "f*ccode", "▏"]) {
    assert.ok(!source.includes(banned), `brand.ts must not contain ${banned}`);
  }
  assert.match(source, /export function startWordmark/);
  assert.match(source, /export function refreshWordmark/);
  assert.match(source, /export function setActivity/, "shell activity state stays intact");
});

test("startWordmark stacks faces, toggles reveal on click, and keeps aria-label fcode", () => {
  const brandModule = loadTsModule("src/components/brand.ts");
  const previousDocument = globalThis.document;
  const faces = {};
  const listeners = {};
  const target = {
    dataset: { formal: "fcode", playful: "f*ckcode" },
    attributes: {},
    innerHTML: "",
    querySelector(selector) {
      return selector === ".wordmark-face" && this.innerHTML.includes("wordmark-face") ? {} : null;
    },
    addEventListener(type, handler) {
      listeners[type] = handler;
    },
    setAttribute(name, value) {
      this.attributes[name] = value;
    },
    click() {
      listeners.click?.({ preventDefault() {} });
    },
    classList: { add() {} },
  };
  try {
    installGlobal("document", { querySelector: () => null });
    brandModule.startWordmark([target], () => false);
    brandModule.refreshWordmark();
    target.click();
  } finally {
    installGlobal("document", previousDocument);
  }
  assert.match(target.innerHTML, /wordmark-formal[^>]*>fcode</);
  assert.match(target.innerHTML, /wordmark-playful[^>]*>f\*ckcode</);
  assert.ok(!target.innerHTML.includes("f*ccode"));
  assert.equal(target.attributes["aria-label"], "fcode");
  assert.equal(target.dataset.revealed, "true");
  assert.equal(faces.value, undefined);
});
