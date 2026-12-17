// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Behavioural tests for the desktop markdown renderer, approval banner and
// chat tool grouping. The TypeScript sources under test are transpiled in
// memory with the project's own typescript package (no build step, no DOM
// library): `../i18n` is stubbed with the real EN dictionary and minimal
// `document` shims cover the element factories used by chat.ts.

import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const desktopRoot = new URL("..", import.meta.url);
const readSrc = (rel) => readFileSync(new URL(rel, desktopRoot), "utf8");

// --- Transpile the TS modules under test -----------------------------------
const require = createRequire(new URL("package.json", desktopRoot).href);
const ts = require("typescript");

const EN = JSON.parse(readSrc("src/i18n/en.json"));
let currentLocale = "en";
const t = (key, params) => {
  const template = EN[key] ?? String(key);
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (raw, name) =>
    params[name] === undefined ? raw : String(params[name]),
  );
};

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
    .replace(/import[^;\n]*from\s+["'][^"']*["'];?/g, (statement) => {
      const match = /from\s+["']([^"']+)["']/.exec(statement);
      const spec = match ? match[1] : "";
      if (spec.endsWith("/i18n") || spec === "../i18n") return `const { t } = globalThis.__stubs.i18n;`;
      if (spec.endsWith("/mascot")) return `const { renderMascotAvatar } = globalThis.__stubs.mascot;`;
      if (spec.endsWith("/format") || spec.endsWith("/markdown")) {
        // Inject exactly the names the import statement binds, so e.g.
        // format.ts (which defines its own `markdown`) is never shadowed.
        const names = /\{([^}]+)\}/.exec(statement)?.[1] ?? "";
        const bound = names
          .split(",")
          .map((part) => part.trim().split(/\s+as\s+/).pop()?.trim())
          .filter(Boolean)
          .join(", ");
        return `const { ${bound} } = globalThis.__stubs.format;`;
      }
      return "";
    })
    .replace(/export\s+(?=(function|const|class)\s)/g, "")
    // `export { a, b };` re-export lists (format.ts) reference the locally
    // imported bindings, which are already in scope for the return below.
    .replace(/export\s*\{[^}]*\};?/g, "");
  const body = `"use strict";\n${transformed}\nreturn { ${extractExportNames(source).join(", ")} };`;
  const factory = new Function(body);
  const previous = globalThis.__stubs;
  globalThis.__stubs = stubs;
  try {
    return factory();
  } finally {
    globalThis.__stubs = previous;
  }
}

function extractExportNames(source) {
  const names = new Set();
  for (const match of source.matchAll(/export\s+(?:function|const|class)\s+([A-Za-z_$][\w$]*)/g)) {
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

// --- Minimal DOM shims (insertAdjacentHTML captures markup per call) -------
class FakeElement {
  constructor(tag) {
    this.tagName = String(tag).toUpperCase();
    this.className = "";
    this.innerHTML = "";
    this.children = [];
    this.dataset = {};
    this._listeners = new Map();
  }
  appendChild(child) {
    this.children.push(child);
    return child;
  }
  insertAdjacentHTML(position, html) {
    this._inserts = this._inserts ?? [];
    this._inserts.push({ position, html });
  }
  addEventListener(type, handler) {
    if (!this._listeners.has(type)) this._listeners.set(type, []);
    this._listeners.get(type).push(handler);
  }
  removeEventListener(type, handler) {
    const list = this._listeners.get(type) ?? [];
    this._listeners.set(type, list.filter((fn) => fn !== handler));
  }
  dispatch(type, event) {
    for (const handler of [...(this._listeners.get(type) ?? [])]) handler(event);
  }
}

const previousDocument = globalThis.document;
const previousNavigator = globalThis.navigator;
const previousSetTimeout = globalThis.setTimeout;
// Node 22 exposes `navigator` as a getter-only global, so install stubs via
// Object.defineProperty (configurable + writable) rather than assignment.
function installGlobal(name, value) {
  Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
}
installGlobal("document", { createElement: (tag) => new FakeElement(tag) });

const clipboardWrites = [];
installGlobal("navigator", {
  clipboard: {
    writeText: async (text) => {
      clipboardWrites.push(text);
    },
  },
});
installGlobal("setTimeout", (fn) => {
  fn();
  return 0;
});

let markdownModule;
let formatModule;
let approvalModule;
let chatModule;
try {
  markdownModule = loadTsModule("src/lib/markdown.ts");
  formatModule = loadTsModule("src/lib/format.ts", {
    format: {
      escapeHtml: markdownModule.escapeHtml,
      inlineMarkdown: markdownModule.inlineMarkdown,
      renderMarkdown: markdownModule.renderMarkdown,
    },
  });
  approvalModule = loadTsModule("src/components/approval.ts", {
    i18n: { t },
    format: { escapeHtml: markdownModule.escapeHtml, formatId: formatModule.formatId },
  });
  chatModule = loadTsModule("src/components/chat.ts", {
    i18n: { t },
    mascot: { renderMascotAvatar: () => "<span class='mascot-avatar-mock'></span>" },
    format: {
      escapeHtml: markdownModule.escapeHtml,
      markdown: formatModule.markdown,
    },
  });
} finally {
  installGlobal("document", previousDocument);
  installGlobal("navigator", previousNavigator);
  installGlobal("setTimeout", previousSetTimeout);
}

const { renderMarkdown } = markdownModule;
const { approvalMarkup } = approvalModule;
const { parseDiff, renderToolCard, renderMessageElement, renderBusyRow, renderToolsMarkup, bindChatInteractions } =
  chatModule;

// --- Markdown: GFM tables ---------------------------------------------------
test("renderMarkdown renders an aligned GFM table in a wrap", () => {
  const html = renderMarkdown(
    ["| Name | Value | Note |", "|:-----|------:|:----:|", "| a | 1 | x |", "| b | 2 | y |"].join("\n"),
  );
  assert.match(html, /class="md-table-wrap"/);
  assert.match(html, /class="md-table"/);
  assert.match(html, /<th[^>]*text-align:left/, "first column is left-aligned");
  assert.match(html, /<th[^>]*text-align:right/, "second column is right-aligned");
  assert.match(html, /<th[^>]*text-align:center/, "third column is centered");
  assert.equal((html.match(/<tr>/g) ?? []).length, 3, "header row + 2 body rows");
  assert.match(html, /<td[^>]*>1<\/td>/);
});

test("renderMarkdown renders headings, hr, blockquote and task lists", () => {
  const html = renderMarkdown(
    [
      "# Title",
      "",
      "---",
      "",
      "> quoted **text**",
      "",
      "- [x] done task",
      "- [ ] open task",
      "- plain item",
      "",
      "1. first",
      "2. second",
    ].join("\n"),
  );
  assert.match(html, /<h1>Title<\/h1>/);
  assert.match(html, /<hr>/);
  assert.match(html, /<blockquote><p>quoted <strong>text<\/strong><\/p><\/blockquote>/);
  assert.match(html, /class="task-item"/);
  assert.match(html, /type="checkbox" disabled checked/);
  assert.match(html, /<ol><li>first<\/li><li>second<\/li><\/ol>/);
});

// --- Markdown: XSS sanitization --------------------------------------------
test("renderMarkdown escapes raw HTML and drops dangerous link destinations", () => {
  const xss = renderMarkdown('<script>alert(1)</script> and <img src=x onerror=alert(1)>');
  assert.doesNotMatch(xss, /<script\b/);
  assert.doesNotMatch(xss, /<img\b/, "raw HTML must never become a live element");
  assert.match(xss, /&lt;script&gt;/);

  const badLink = renderMarkdown("[click](javascript:alert(1)) and [data](data:text/html;base64,AAAA)");
  assert.doesNotMatch(badLink, /javascript:/);
  assert.doesNotMatch(badLink, /data:text\/html/);
  assert.doesNotMatch(badLink, /<a /);
  assert.match(badLink, /\bclick\b/, "link text survives with the destination dropped");

  const badImage = renderMarkdown("![x](data:image/svg+xml;base64,AAAA)");
  assert.doesNotMatch(badImage, /<img/);
  assert.match(badImage, /<p>x<\/p>/, "alt text survives with the data: source dropped");

  const badScheme = renderMarkdown("[x](java\nscript:alert(1))");
  assert.doesNotMatch(badScheme, /<a /);

  const good = renderMarkdown("[docs](https://example.com/docs \"Docs\")");
  assert.match(good, /<a href="https:\/\/example\.com\/docs" title="Docs" target="_blank" rel="noopener noreferrer">docs<\/a>/);

  const bare = renderMarkdown("visit https://example.com/path.");
  assert.match(bare, /<a href="https:\/\/example\.com\/path"[^>]*>https:\/\/example\.com\/path<\/a>\./);

  const attrBreak = renderMarkdown('[x](https://example.com/"onmouseover="bad)');
  assert.doesNotMatch(attrBreak, /onmouseover="bad"/);
});

// --- Markdown: fenced code blocks ------------------------------------------
test("renderMarkdown renders fenced code with Copy button, token spans and language", () => {
  const code = [
    "```ts",
    'const x = 42; // answer',
    'const s = "hi";',
    "```",
  ].join("\n");
  const html = renderMarkdown(code);
  assert.match(html, /class="code-block"/);
  assert.match(html, /class="code-head"/);
  assert.match(html, /class="code-lang">ts</);
  assert.match(html, /data-copy-code="const x = 42; \/\/ answer\nconst s = &quot;hi&quot;;"/);
  assert.match(html, /class="code-copy"[^>]*>Copy<\/button>/);
  assert.match(html, /class="tok-kw">const</);
  assert.match(html, /class="tok-num">42</);
  assert.match(html, /class="tok-str">&quot;hi&quot;</);
  assert.match(html, /class="tok-com">\/\/ answer</);
  assert.doesNotMatch(html, /data-open-artifact-lang/, "ts blocks get no Preview button");
});

test("renderMarkdown adds Preview buttons only for html/svg/mermaid fences", () => {
  for (const lang of ["html", "svg", "mermaid"]) {
    const html = renderMarkdown("```" + lang + "\n<x>\n```");
    assert.match(html, new RegExp(`data-open-artifact-lang="${lang}"`), `${lang} must offer Preview`);
    assert.match(html, /data-open-artifact-code="&lt;x&gt;"/, `${lang} code payload is escaped`);
    assert.match(html, /class="code-preview-btn"[^>]*>Preview</);
  }
});

// --- Approval banner ---------------------------------------------------------
test("approvalMarkup hides the banner completely once resolved", () => {
  for (const state of ["approved_for_session", "approved", "denied", "completed"]) {
    assert.equal(approvalMarkup({ state, kind: "shell", summary: "s" }, false), "", `${state} must hide`);
  }
  assert.equal(approvalMarkup(null, false), "");
  assert.equal(approvalMarkup(undefined, false), "");
  const pending = approvalMarkup({ state: "pending", kind: "shell", summary: "run ls" }, false);
  assert.match(pending, /class="approval-card"/);
  assert.match(pending, /data-approval="approve"/);
  const implicit = approvalMarkup({ kind: "shell", summary: "run ls" }, false);
  assert.match(implicit, /class="approval-card"/, "missing state defaults to pending");
});

// --- Chat tool grouping ------------------------------------------------------
function tool(name, i, ok = true) {
  return { callId: `c${i}`, tool: name, target: `file-${i}.ts`, ok, output: `out ${i}` };
}

test("12 consecutive read_file calls group into exactly one .tool-group", () => {
  const tools = Array.from({ length: 12 }, (_, i) => tool("read_file", i));
  const html = renderToolsMarkup(tools);
  assert.equal((html.match(/class="tool-group"/g) ?? []).length, 1);
  assert.match(html, /<details class="tool-group"><summary>/);
  assert.match(html, /class="tool-group-items"/);
  assert.equal((html.match(/class="tool-card"/g) ?? []).length, 12, "cards stay inside the group");
  assert.match(html, /Explored 12 files · 0 searches/);
});

test("group summary counts files and searches separately", () => {
  const tools = [tool("read_file", 0), tool("search", 1), tool("glob_files", 2)];
  const html = renderToolsMarkup(tools);
  assert.match(html, /Explored 2 files · 1 searches/);
});

test("non-read tools stay compact .tool-card rows and break runs", () => {
  const mixed = renderToolsMarkup([tool("run_shell", 0), tool("edit_file", 1)]);
  assert.doesNotMatch(mixed, /tool-group/);
  assert.equal((mixed.match(/class="tool-card"/g) ?? []).length, 2);

  const interrupted = renderToolsMarkup([
    tool("read_file", 0),
    tool("read_file", 1),
    tool("run_shell", 2),
    tool("search", 3),
    tool("search", 4),
  ]);
  assert.equal((interrupted.match(/class="tool-group"/g) ?? []).length, 2, "one group per run");
  assert.equal((interrupted.match(/class="tool-card"/g) ?? []).length, 5);
  assert.match(interrupted, /class="tool-card"/);
});

test("a lone inspection call renders as a plain card", () => {
  const html = renderToolsMarkup([tool("read_file", 0)]);
  assert.doesNotMatch(html, /tool-group/);
  assert.match(html, /class="tool-card"/);
});

test("renderToolCard and parseDiff keep their existing behaviour", () => {
  const card = renderToolCard(tool("edit_file", 0));
  assert.match(card, /<details class="tool-card">/);
  assert.match(card, /edit_file/);

  const diff = parseDiff(["+ 12 | added", "- 3 | removed", "context"].join("\n"));
  assert.deepEqual(diff, [
    { marker: "+", text: "added", oldLine: null, newLine: 12 },
    { marker: "-", text: "removed", oldLine: 3, newLine: null },
  ]);
});

// --- Chat element renders + interaction delegation ---------------------------
test("renderMessageElement groups tools and renderBusyRow still works", () => {
  let element;
  try {
    installGlobal("document", { createElement: (tag) => new FakeElement(tag) });
    element = renderMessageElement({
      role: "assistant",
      text: "done",
      tools: Array.from({ length: 12 }, (_, i) => tool("read_file", i)),
    });
    const busy = renderBusyRow("working…");
    assert.match(busy.innerHTML, /working…/);
  } finally {
    installGlobal("document", previousDocument);
  }
  const joined = element.children
    .flatMap((child) => child._inserts ?? [])
    .map((entry) => entry.html)
    .join("\n");
  assert.equal((joined.match(/class="tool-group"/g) ?? []).length, 1);
  assert.match(joined, /<p>done<\/p>/);
});

test("bindChatInteractions copies code and opens artifacts via delegation", async () => {
  const container = new FakeElement("div");
  clipboardWrites.length = 0;
  const opened = [];
  let copyCount = 0;
  const unsubscribe = bindChatInteractions(container, {
    onCopyCode: () => {
      copyCount += 1;
    },
    onOpenArtifact: (kind, code) => opened.push([kind, code]),
  });
  assert.equal(typeof unsubscribe, "function");

  const copyButton = {
    dataset: { copyCode: "const a = 1;" },
    textContent: "Copy",
    isConnected: true,
    closest: (selector) => (selector === "[data-copy-code]" ? copyButton : null),
    getAttribute: () => null,
  };
  const previewButton = {
    dataset: { openArtifactLang: "html", openArtifactCode: "<p>hi</p>" },
    closest: (selector) => (selector === "[data-open-artifact-lang]" ? previewButton : null),
    getAttribute: () => null,
  };

  try {
    // The copy helper resolves clipboard/document at click time, so keep the
    // stubs installed for the duration of the dispatch (see harness setup).
    installGlobal("document", { createElement: (tag) => new FakeElement(tag) });
    installGlobal("navigator", {
      clipboard: {
        writeText: async (text) => {
          clipboardWrites.push(text);
        },
      },
    });
    container.dispatch("click", { target: copyButton });
    await new Promise((resolve) => setImmediate(resolve));
    assert.deepEqual(clipboardWrites, ["const a = 1;"]);
    assert.equal(copyCount, 1);
    assert.equal(copyButton.textContent, "Copied");

    container.dispatch("click", { target: previewButton });
    assert.deepEqual(opened, [["html", "<p>hi</p>"]]);
  } finally {
    installGlobal("document", previousDocument);
    installGlobal("navigator", previousNavigator);
  }

  unsubscribe();
  container.dispatch("click", { target: previewButton });
  assert.equal(opened.length, 1, "unsubscribed listener must not fire");
});

// --- format.ts delegation ----------------------------------------------------
test("format.markdown delegates to the GFM renderer and keeps all exports", () => {
  assert.equal(typeof formatModule.escapeHtml, "function");
  assert.equal(typeof formatModule.inlineMarkdown, "function");
  assert.equal(typeof formatModule.markdown, "function");
  assert.equal(typeof formatModule.formatId, "function");
  assert.equal(typeof formatModule.statusClass, "function");
  assert.equal(typeof formatModule.workspaceName, "function");
  assert.equal(typeof formatModule.modelWithEffort, "function");
  assert.equal(typeof formatModule.humanStatus, "function");
  assert.equal(typeof formatModule.relativeTime, "function");
  assert.match(formatModule.markdown("# Hi"), /<h1>Hi<\/h1>/);
  assert.match(formatModule.markdown("```ts\nx\n```"), /class="code-block"/);
});
