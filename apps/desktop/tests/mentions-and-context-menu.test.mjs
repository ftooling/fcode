// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Behavioural tests for the git-file mention matcher and the centralized
// context menu primitive.

import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const desktopRoot = new URL("..", import.meta.url);
const require = createRequire(new URL("package.json", desktopRoot).href);
const ts = require("typescript");
const { JSDOM } = require("jsdom");

function readSrc(rel) {
  return readFileSync(new URL(rel, desktopRoot), "utf8");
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
  for (const match of outputText.matchAll(/export\s+(?:async\s+)?(?:function|const|let|var|class)\s+([A-Za-z_$][\w$]*)/g)) {
    exportNames.add(match[1]);
  }
  const transformed = outputText
    .replace(/import\s+([^;\n]+?)\s+from\s+["']([^"']+)["'];?/g, (_statement, clause, spec) => {
      if (!(spec in stubs)) return "";
      const sourceRef = `globalThis.__mentionStubs[${JSON.stringify(spec)}]`;
      const namespace = /^\*\s+as\s+([A-Za-z_$][\w$]*)/.exec(clause.trim());
      if (namespace) return `const ${namespace[1]} = ${sourceRef};`;
      const names = /\{([^}]+)\}/.exec(clause)?.[1] ?? "";
      const bound = names.split(",").map((part) => part.trim().split(/\s+as\s+/).pop()?.trim()).filter(Boolean).join(", ");
      return `const { ${bound} } = ${sourceRef};`;
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "");
  const factory = new Function(`"use strict";\n${transformed}\nreturn { ${[...exportNames].join(", ")} };`);
  const previous = globalThis.__mentionStubs;
  globalThis.__mentionStubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__mentionStubs = previous;
  }
}

const mentions = loadTsModule("src/lib/mentions.ts");
const floating = loadTsModule("src/ui/floating.ts");
const contextMenu = loadTsModule("src/ui/context-menu.ts", {
  "./floating": { computeFloatingGeometry: floating.computeFloatingGeometry },
});

const files = [
  "Cargo.toml",
  "README.md",
  "apps/desktop/src/components/shell-composer.ts",
  "crates/fcode-daemon/src/dispatcher.rs",
];

test("fuzzyMatchFiles prefers basename matches and highlights matched characters", () => {
  const matches = mentions.fuzzyMatchFiles(files, "cmps", 10);
  assert.equal(matches[0].file, "apps/desktop/src/components/shell-composer.ts");
  const html = mentions.renderHighlightedMention("apps/desktop/src/components/shell-composer.ts", "cmps");
  assert.match(html, /<mark>c<\/mark>/);
  assert.match(html, /class="mention-base"/);
  assert.match(html, /class="mention-dir"/);
  assert.ok(!html.includes("<script"));
});

test("renderHighlightedMention escapes markup characters in file paths", () => {
  const html = mentions.renderHighlightedMention("src/<evil>&x.ts", "evil");
  assert.ok(!html.includes("<evil>"));
  assert.ok(html.includes("&lt;"));
  assert.ok(html.includes("&gt;"));
  assert.ok(html.includes("&amp;"));
});

test("parseMentionPaths resolves escaped-space tokens and ignores unknown files", () => {
  const list = ["docs/My Guide.md", "src/main.rs"];
  const text = "summarize @docs/My\\ Guide.md and @missing.md and @src/main.rs";
  assert.deepEqual(mentions.parseMentionPaths(text, list), ["docs/My Guide.md", "src/main.rs"]);
  assert.equal(mentions.mentionToken("docs/My Guide.md"), "@docs/My\\ Guide.md");
});

test("mentionToken escapes @ in filenames so tokens round-trip", () => {
  const list = ["src/email@handler.ts"];
  const token = mentions.mentionToken("src/email@handler.ts");
  assert.equal(token, "@src/email\\@handler.ts");
  assert.deepEqual(mentions.parseMentionPaths(`read ${token}`, list), ["src/email@handler.ts"]);
  assert.deepEqual(mentions.parseMentionPaths("mail user@comp", list), []);
});

function setupDom() {
  const dom = new JSDOM("<!doctype html><html><body><button id='anchor'>anchor</button></body></html>", {
    url: "http://localhost/",
    pretendToBeVisual: true,
  });
  const win = dom.window;
  const names = ["window", "document", "HTMLElement", "Element", "Node", "Event", "MouseEvent", "KeyboardEvent"];
  const previous = new Map();
  for (const name of names) {
    previous.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, { value: win[name], configurable: true, writable: true });
  }
  const restore = () => {
    for (const name of names) {
      const descriptor = previous.get(name);
      if (descriptor) Object.defineProperty(globalThis, name, descriptor);
      else delete globalThis[name];
    }
    win.close();
  };
  return { dom, window: win, document: win.document, restore };
}

test("openContextMenu renders items, clamps inside margin, supports keyboard, and closes on Escape", () => {
  const env = setupDom();
  try {
    let selected = "";
    const anchor = env.document.querySelector("#anchor");
    contextMenu.openContextMenu({
      x: -20,
      y: -10,
      anchor,
      label: "Test menu",
      items: [
        { id: "first", label: "First action", onSelect: () => { selected = "first"; } },
        { id: "sep", label: "", separator: true },
        { id: "second", label: "Second action", danger: true, onSelect: () => { selected = "second"; } },
      ],
    });
    const surface = env.document.querySelector("#fcode-context-menu");
    assert.equal(surface.hidden, false);
    assert.equal(surface.getAttribute("role"), "menu");
    assert.equal(surface.getAttribute("aria-label"), "Test menu");
    assert.ok(Number.parseFloat(surface.style.left) >= 8);
    assert.ok(Number.parseFloat(surface.style.top) >= 8);
    assert.equal(surface.dataset.placement.startsWith("bottom"), true);

    const first = surface.querySelector("[data-context-item='first']");
    assert.equal(env.document.activeElement, first);
    env.document.dispatchEvent(new env.window.KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    assert.equal(env.document.activeElement.dataset.contextItem, "second");
    first.click();
    assert.equal(selected, "first");
    assert.equal(contextMenu.isContextMenuOpen(), false);
    assert.equal(surface.hidden, true);

    contextMenu.openContextMenu({
      x: 50,
      y: 50,
      items: [{ id: "one", label: "One", onSelect: () => {} }],
    });
    assert.equal(contextMenu.isContextMenuOpen(), true);
    env.document.dispatchEvent(new env.window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    assert.equal(contextMenu.isContextMenuOpen(), false);
    assert.equal(anchor.focus !== undefined, true);
  } finally {
    env.restore();
  }
});
