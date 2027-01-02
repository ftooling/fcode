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
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|class)\s)/g, "")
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
  for (const match of source.matchAll(/export\s+(?:async\s+)?(?:function|const|class)\s+([A-Za-z_$][\w$]*)/g)) {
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
const { parseDiff, renderToolCard, renderMessageElement, renderBusyRow, renderToolsMarkup, bindChatInteractions, toolCategory, toolGroupKey, toolGroupSummary, messageActionsMarkup, expandedToolGroups, setToolGroupOpen, resetChatViewState, renderMessageImages } =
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

test("renderMarkdown keeps shorter fence-like lines literal inside a longer fence", () => {
  const payload = [
    "````text",
    "```", 
    "![probe](https://example.invalid/pixel)",
    "```",
    "````",
  ].join("\n");
  const html = renderMarkdown(payload);
  assert.doesNotMatch(html, /<img\b/, "fence content must not become a live image");
  assert.match(html, /class="code-block"/);
  assert.match(html, /!\[probe\]\(https:\/\/example\.invalid\/pixel\)/);
});

test("fencedLiteralBlock measures fences through CR line endings like renderMarkdown", () => {
  const actions = loadTsModule("src/state/actions-session.ts", { i18n: { t }, format: {} });
  for (const sep of ["\r", "\r\n"]) {
    const payload = [
      "failing: allocator leak",
      "```",
      "![probe](https://example.invalid/pixel)",
      "```",
      "exit code 101",
    ].join(sep);
    const block = actions.fencedLiteralBlock(payload);
    const fence = /^(~~~+|`{3,})/.exec(block)?.[1] ?? "";
    const marker = fence[0] ?? "";
    const lines = payload.replace(/\r\n?/g, "\n").split("\n");
    const longestRun = Math.max(
      0,
      ...lines.map(
        (line) => new RegExp(`^\\s{0,3}(\\${marker}{3,})`).exec(line)?.[1].length ?? 0,
      ),
    );
    assert.ok(
      fence.length > longestRun,
      `wrapper fence must outgrow every embedded ${marker} run for ${JSON.stringify(sep)}`,
    );
    assert.ok(!block.includes("\r"), "the literal block normalizes CR line endings");
    const html = renderMarkdown(block);
    assert.doesNotMatch(html, /<img\b/, "the hidden fence must not close the wrapper early");
    assert.match(html, /!\[probe\]\(https:\/\/example\.invalid\/pixel\)/);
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
  assert.match(html, /<details class="tool-group"[^>]*><summary>/);
  assert.match(html, /data-tool-group-key="/, "groups carry a stable key for persistent disclosure state");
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

test("tool group open state is derived from the persistent keyed Set", () => {
  resetChatViewState();
  const tools = [tool("read_file", 0), tool("read_file", 1)];
  const closed = renderToolsMarkup(tools, "message:0");
  assert.match(closed, /data-tool-group-key="/);
  assert.doesNotMatch(closed, /<details class="tool-group"[^>]* open/);
  const key = /data-tool-group-key="([^"]+)"/.exec(closed)?.[1];
  assert.ok(key);
  setToolGroupOpen(key, true);
  assert.equal(expandedToolGroups.has(key), true);
  const open = renderToolsMarkup(tools, "message:0");
  assert.match(open, /<details class="tool-group"[^>]* open/);
  setToolGroupOpen(key, false);
  assert.equal(expandedToolGroups.has(key), false);
  resetChatViewState();
});

test("message image attachments render as clickable thumbnails for the lightbox", () => {
  const markup = renderMessageImages([
    { name: "shot.png", mimeType: "image/png", dataBase64: "AAAA", width: 16, height: 16 },
  ]);
  assert.match(markup, /class="message-image-button"/);
  assert.match(markup, /data-image-preview="1"/);
  assert.match(markup, /class="message-image-thumb"/);
  assert.match(markup, /src="data:image\/png;base64,AAAA"/);
  assert.match(markup, /aria-label="Preview shot\.png"/);
  assert.equal(renderMessageImages([]), "");
  assert.equal(renderMessageImages([{ name: "x", src: "javascript:alert(1)" }]), "");
});

// --- Multi-category smart tool grouping -------------------------------------
function toolWithOk(name, i, ok, output = `out ${i}`) {
  return { callId: `c${i}`, tool: name, target: `file-${i}.ts`, ok, output };
}

test("toolCategory maps every semantic bucket and isolates unknown tools", () => {
  for (const name of ["read_file", "glob_files", "search", "list_dir", "git_status", "git_diff", "git_log"]) {
    assert.equal(toolCategory(name), "explore", `${name} is explore`);
  }
  assert.equal(toolCategory("web_fetch"), "web");
  assert.equal(toolCategory("docs_lookup"), "web");
  assert.equal(toolCategory("run_command"), "command");
  assert.equal(toolCategory("project_diagnostics"), "command");
  assert.equal(toolCategory("edit_file"), "edit");
  assert.equal(toolCategory("write_file"), "edit");
  assert.equal(toolCategory("delete_file"), "edit");
  assert.equal(toolCategory("skill"), "skill");
  assert.equal(toolGroupKey("skill"), "skill");
  assert.equal(toolCategory("run_shell"), "other");
  assert.equal(toolGroupKey("run_shell"), "other:run_shell");
  assert.notEqual(toolGroupKey("run_shell"), toolGroupKey("mystery_tool"));
  assert.equal(toolGroupKey("search"), "explore");
});

test("web, command and edit runs collapse into category groups", () => {
  const web = renderToolsMarkup([tool("web_fetch", 0), tool("docs_lookup", 1)]);
  assert.equal((web.match(/class="tool-group"/g) ?? []).length, 1);
  assert.match(web, /Fetched 2 pages/);
  assert.equal((web.match(/class="tool-card"/g) ?? []).length, 2);

  const skills = renderToolsMarkup([tool("skill", 0), tool("skill", 1)]);
  assert.equal((skills.match(/class="tool-group"/g) ?? []).length, 1);
  assert.match(skills, /Loaded 2 skills/);

  const command = renderToolsMarkup([tool("run_command", 0), tool("project_diagnostics", 1)]);
  assert.equal((command.match(/class="tool-group"/g) ?? []).length, 1);
  assert.match(command, /Ran 2 commands/);

  const edit = renderToolsMarkup([tool("edit_file", 0), tool("write_file", 1), tool("delete_file", 2)]);
  assert.equal((edit.match(/class="tool-group"/g) ?? []).length, 1);
  assert.match(edit, /Edited 3 files/);
  assert.equal((edit.match(/class="tool-card"/g) ?? []).length, 3);
});

test("unknown tools only group with the same tool name", () => {
  const same = renderToolsMarkup([tool("run_shell", 0), tool("run_shell", 1), tool("run_shell", 2)]);
  assert.equal((same.match(/class="tool-group"/g) ?? []).length, 1);
  assert.match(same, /Called run_shell 3 times/);

  const different = renderToolsMarkup([tool("run_shell", 0), tool("mystery_tool", 1)]);
  assert.doesNotMatch(different, /tool-group/);
  assert.equal((different.match(/class="tool-card"/g) ?? []).length, 2);
});

test("mixed categories produce one group per consecutive run and keep cards", () => {
  const html = renderToolsMarkup([
    tool("read_file", 0),
    tool("search", 1),
    tool("run_command", 2),
    tool("edit_file", 3),
    tool("web_fetch", 4),
    tool("web_fetch", 5),
    tool("run_shell", 6),
  ]);
  assert.equal((html.match(/class="tool-group"/g) ?? []).length, 2, "explore and web runs group");
  assert.match(html, /Explored 1 files · 1 searches/);
  assert.match(html, /Fetched 2 pages/);
  assert.equal((html.match(/class="tool-card"/g) ?? []).length, 7, "every call stays available");
});

test("a failed call adds a red error pill to the group", () => {
  const html = renderToolsMarkup([
    toolWithOk("read_file", 0, true),
    toolWithOk("read_file", 1, false),
    toolWithOk("search", 2, false),
  ]);
  assert.equal((html.match(/class="tool-group"/g) ?? []).length, 1);
  assert.match(html, /class="tool-group-error"/);
  assert.match(html, /\(2 error\)/);
  assert.doesNotMatch(html, /tool-group-pending/);
});

test("a running call adds a pending dot without an error pill", () => {
  const html = renderToolsMarkup([
    toolWithOk("web_fetch", 0, true),
    toolWithOk("docs_lookup", 1, undefined),
  ]);
  assert.match(html, /class="tool-group-pending"/);
  assert.doesNotMatch(html, /tool-group-error/);
});

test("expanded groups keep each card's target and full output", () => {
  const html = renderToolsMarkup([tool("edit_file", 0), tool("write_file", 1)]);
  assert.match(html, /class="tool-group-items"/);
  assert.match(html, /file-0\.ts/);
  assert.match(html, /file-1\.ts/);
  assert.match(html, /out 0/);
  assert.match(html, /out 1/);
});

test("toolGroupSummary covers every category", () => {
  assert.equal(toolGroupSummary([tool("read_file", 0), tool("search", 1)]), "Explored 1 files · 1 searches");
  assert.equal(toolGroupSummary([tool("web_fetch", 0), tool("web_fetch", 1)]), "Fetched 2 pages");
  assert.equal(toolGroupSummary([tool("run_command", 0)]), "Ran 1 commands");
  assert.equal(toolGroupSummary([tool("edit_file", 0)]), "Edited 1 files");
  assert.equal(toolGroupSummary([tool("skill", 0), tool("skill", 1)]), "Loaded 2 skills");
  assert.equal(toolGroupSummary([tool("run_shell", 0)]), "Called run_shell 1 times");
});

test("skill group summary counts only successful loads", () => {
  const tools = [
    toolWithOk("skill", 0, true),
    toolWithOk("skill", 1, false),
    toolWithOk("skill", 2, undefined),
  ];
  assert.equal(toolGroupSummary(tools), "Loaded 1 skills");
  const html = renderToolsMarkup(tools);
  assert.match(html, /Loaded 1 skills/);
});

// --- Message hover actions ---------------------------------------------------
test("messageActionsMarkup offers Copy for assistants and Copy + Edit for users", () => {
  const assistant = messageActionsMarkup({ role: "assistant", text: "**done**", tools: [] });
  assert.match(assistant, /class="message-actions"/);
  assert.match(assistant, /data-copy-message="\*\*done\*\*"/);
  assert.doesNotMatch(assistant, /data-edit-resend/);

  const user = messageActionsMarkup({ role: "user", text: "fix the bug", tools: [] });
  assert.match(user, /data-copy-message="fix the bug"/);
  assert.match(user, /data-edit-resend="fix the bug"/);
  assert.match(user, /Edit &amp; resend/);

  assert.equal(messageActionsMarkup({ role: "system", text: "note", tools: [] }), "");
  assert.equal(messageActionsMarkup({ role: "assistant", text: "   ", tools: [] }), "");
});

test("renderMessageElement injects hover actions into the message head", () => {
  let element;
  try {
    installGlobal("document", { createElement: (tag) => new FakeElement(tag) });
    element = renderMessageElement({
      role: "user",
      text: "refactor this",
      tools: [],
    });
  } finally {
    installGlobal("document", previousDocument);
  }
  const headMarkup = (element.children[0]._inserts ?? []).map((entry) => entry.html).join("\n");
  assert.match(headMarkup, /class="message-actions"/);
  assert.match(headMarkup, /data-copy-message="refactor this"/);
  assert.match(headMarkup, /data-edit-resend="refactor this"/);
});

test("renderMessageElement marks streaming assistant bubbles", () => {
  let streaming;
  let settled;
  try {
    installGlobal("document", { createElement: (tag) => new FakeElement(tag) });
    streaming = renderMessageElement({
      role: "assistant",
      text: "partial",
      tools: [],
      streaming: true,
    });
    settled = renderMessageElement({
      role: "assistant",
      text: "final",
      tools: [],
    });
  } finally {
    installGlobal("document", previousDocument);
  }
  assert.match(streaming.className, /\bmessage assistant streaming\b/);
  assert.doesNotMatch(settled.className, /streaming/);
});

test("bindChatInteractions copies a raw message and loads edit-and-resend text", async () => {
  const container = new FakeElement("div");
  clipboardWrites.length = 0;
  const copied = [];
  const prompt = {
    value: "",
    focused: false,
    events: [],
    focus() { this.focused = true; },
    dispatchEvent(event) { this.events.push(event.type); },
  };
  const copyButton = {
    dataset: { copyMessage: "# Title\n\nraw **markdown**" },
    textContent: "Copy",
    isConnected: true,
    closest: (selector) => (selector === "[data-copy-message]" ? copyButton : null),
    getAttribute: () => null,
  };
  const editButton = {
    dataset: { editResend: "make it better" },
    textContent: "Edit & resend",
    closest: (selector) => (selector === "[data-edit-resend]" ? editButton : null),
    getAttribute: () => null,
  };
  const unsubscribe = bindChatInteractions(container, {
    onCopyMessage: (text) => copied.push(text),
  });
  try {
    installGlobal("document", {
      createElement: (tag) => new FakeElement(tag),
      querySelector: (selector) => (selector === "#prompt" ? prompt : null),
    });
    installGlobal("navigator", {
      clipboard: { writeText: async (text) => { clipboardWrites.push(text); } },
    });

    container.dispatch("click", { target: copyButton });
    await new Promise((resolve) => setImmediate(resolve));
    assert.deepEqual(clipboardWrites, ["# Title\n\nraw **markdown**"]);
    assert.deepEqual(copied, ["# Title\n\nraw **markdown**"]);
    assert.equal(copyButton.textContent, "Copied");

    container.dispatch("click", { target: editButton });
    assert.equal(prompt.value, "make it better");
    assert.equal(prompt.focused, true);
    assert.deepEqual(prompt.events, ["input"]);
  } finally {
    installGlobal("document", previousDocument);
    installGlobal("navigator", previousNavigator);
  }
  unsubscribe();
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
