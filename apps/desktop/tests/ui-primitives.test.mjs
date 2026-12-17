// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Behavioural tests for the centralized desktop UI primitives. The pure
// geometry and picker-markup modules are transpiled in memory with the
// project's TypeScript package; DOM lifecycle primitives are exercised with
// jsdom.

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

function loadTsModule(rel) {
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

  const body = `"use strict";\n${outputText
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "")}\nreturn { ${[...exportNames].join(", ")} };`;

  return new Function(body)();
}

const floating = loadTsModule("src/ui/floating.ts");
const picker = loadTsModule("src/ui/picker.ts");
const modal = loadTsModule("src/ui/modal.ts");
const appShell = loadTsModule("src/ui/app-shell.ts");

function setupDom(html = "") {
  const dom = new JSDOM(`<!doctype html><html><body>${html}</body></html>`, {
    url: "http://localhost/",
    pretendToBeVisual: true,
  });
  const win = dom.window;
  const names = [
    "window",
    "document",
    "HTMLElement",
    "Element",
    "Node",
    "Event",
    "MouseEvent",
    "KeyboardEvent",
    "CustomEvent",
    "HTMLInputElement",
  ];
  const previous = new Map();
  for (const name of names) {
    previous.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, {
      value: win[name],
      configurable: true,
      writable: true,
    });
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

// --- computeFloatingGeometry -------------------------------------------------

const { computeFloatingGeometry } = floating;

function anchor(left, top, width, height) {
  return { left, top, right: left + width, bottom: top + height, width, height };
}

test("computeFloatingGeometry: default bottom-start placement sits below the anchor", () => {
  const geometry = computeFloatingGeometry(
    anchor(100, 100, 80, 30),
    { width: 240, height: 160 },
    { width: 1000, height: 800 },
  );
  assert.equal(geometry.placement, "bottom-start");
  assert.equal(geometry.left, 100);
  assert.equal(geometry.top, 136);
  assert.equal(geometry.maxHeight, 656);
  assert.equal(geometry.maxWidth, 984);
  assert.ok(geometry.top + 160 <= 800 - 8);
});

test("computeFloatingGeometry: near right edge shifts left inside 8px margin", () => {
  const geometry = computeFloatingGeometry(
    anchor(900, 100, 80, 30),
    { width: 300, height: 200 },
    { width: 1000, height: 800 },
  );
  assert.equal(geometry.left, 692);
  assert.ok(geometry.left >= 8);
  assert.ok(geometry.left + 300 <= 1000 - 8, "surface must stay inside right margin");
});

test("computeFloatingGeometry: bottom-end aligns to anchor right then clamps", () => {
  const aligned = computeFloatingGeometry(
    anchor(100, 100, 80, 30),
    { width: 300, height: 200 },
    { width: 1000, height: 800 },
    { placement: "bottom-end" },
  );
  assert.equal(aligned.left, 8);
  assert.equal(aligned.placement, "bottom-end");

  const shifted = computeFloatingGeometry(
    anchor(900, 100, 80, 30),
    { width: 300, height: 200 },
    { width: 1000, height: 800 },
    { placement: "bottom-end" },
  );
  assert.equal(shifted.left, 680);
  assert.ok(shifted.left + 300 <= 1000 - 8);
});

test("computeFloatingGeometry: near bottom edge flips to top-start inside margin", () => {
  const geometry = computeFloatingGeometry(
    anchor(100, 700, 80, 30),
    { width: 300, height: 200 },
    { width: 1000, height: 800 },
  );
  assert.equal(geometry.placement, "top-start");
  assert.equal(geometry.top, 494);
  assert.ok(geometry.top >= 8);
  assert.ok(geometry.top + 200 <= 800 - 8, "flipped surface stays inside bottom margin");
  assert.equal(geometry.maxHeight, 298);
  assert.ok(geometry.top + geometry.maxHeight <= 800 - 8);
});

test("computeFloatingGeometry: top placement flips to bottom when above is too small", () => {
  const geometry = computeFloatingGeometry(
    anchor(100, 30, 80, 30),
    { width: 240, height: 150 },
    { width: 1000, height: 800 },
    { placement: "top-start" },
  );
  assert.equal(geometry.placement, "bottom-start");
  assert.equal(geometry.top, 66);
  assert.ok(geometry.top + 150 <= 800 - 8);
});

test("computeFloatingGeometry: tiny viewport clamps maxHeight/maxWidth and keeps margins", () => {
  const viewport = { width: 320, height: 180 };
  const surface = { width: 600, height: 500 };
  const geometry = computeFloatingGeometry(
    anchor(150, 40, 50, 30),
    surface,
    viewport,
  );

  assert.equal(geometry.maxWidth, 320 - 16);
  assert.ok(geometry.maxHeight <= 180 - 16);
  assert.equal(geometry.maxHeight, 96);
  assert.ok(geometry.left >= 8, "left margin preserved");
  assert.ok(geometry.top >= 8, "top margin preserved");
  assert.ok(geometry.left + Math.min(surface.width, geometry.maxWidth) <= 320 - 8);
  assert.ok(geometry.top + Math.min(surface.height, geometry.maxHeight) <= 180 - 8);
});

// --- renderSearchablePickerMarkup -------------------------------------------

const { filterPickerItems, renderSearchablePickerMarkup } = picker;

const pickerItems = [
  {
    id: "gpt",
    label: "GPT-5",
    subtitle: "OpenAI flagship",
    section: "Ready",
    badge: "online",
    badgeTone: "ready",
    active: true,
    meta: { ctx: "128k" },
  },
  {
    id: "claude",
    label: "Claude Sonnet",
    subtitle: "Anthropic balanced",
    section: "Providers",
    badge: "degraded",
    badgeTone: "dirty",
  },
  {
    id: "local",
    label: "Local Ollama",
    subtitle: "Offline runtime",
    section: "Local",
    badge: "clean",
    badgeTone: "clean",
  },
];

function countOptions(markup) {
  return (markup.match(/role="option"/g) ?? []).length;
}

test("renderSearchablePickerMarkup: renders searchbox and listbox roles", () => {
  const markup = renderSearchablePickerMarkup({
    title: "Choose model",
    searchPlaceholder: "Search models…",
    items: pickerItems,
    headerHtml: '<div data-header="picker">Header</div>',
    footerHtml: '<div data-footer="picker">Footer</div>',
    itemAttr: "data-model-id",
  });

  assert.match(markup, /role="searchbox"/);
  assert.match(markup, /role="listbox"/);
  assert.match(markup, /placeholder="Search models…"/);
  assert.match(markup, /Choose model/);
  assert.match(markup, /data-header="picker"/);
  assert.match(markup, /data-footer="picker"/);
  assert.equal(countOptions(markup), 3);
  assert.match(markup, /data-model-id="gpt"/);
  assert.match(markup, /role="option"/);
  assert.match(markup, /aria-selected="true"[^>]*data-picker-item="gpt"|data-picker-item="gpt"[^>]*aria-selected="true"/);
  assert.match(markup, /data-badge-tone="ready"/);
  assert.match(markup, /data-meta-key="ctx">128k/);
});

test("renderSearchablePickerMarkup: filters by label, subtitle and section", () => {
  const byLabel = renderSearchablePickerMarkup({
    title: "Models",
    query: "claude",
    items: pickerItems,
  });
  assert.equal(countOptions(byLabel), 1);
  assert.match(byLabel, /Claude Sonnet/);
  assert.doesNotMatch(byLabel, /GPT-5/);

  const bySubtitle = renderSearchablePickerMarkup({
    title: "Models",
    query: "offline",
    items: pickerItems,
  });
  assert.equal(countOptions(bySubtitle), 1);
  assert.match(bySubtitle, /Local Ollama/);

  const bySection = renderSearchablePickerMarkup({
    title: "Models",
    query: "PROVIDERS",
    items: pickerItems,
  });
  assert.equal(countOptions(bySection), 1);
  assert.match(bySection, /Claude Sonnet/);
});

test("renderSearchablePickerMarkup: shows empty state and escapes markup", () => {
  const noResults = renderSearchablePickerMarkup({
    title: "Plugins",
    query: "does-not-exist",
    emptyText: "Nothing matches that search",
    items: pickerItems,
  });
  assert.equal(countOptions(noResults), 0);
  assert.match(noResults, /Nothing matches that search/);
  assert.match(noResults, /role="listbox"/);

  const escaped = renderSearchablePickerMarkup({
    title: "XSS <check>",
    query: "",
    items: [
      {
        id: 'bad" id="x',
        label: "<img src=x onerror=alert(1)>",
        subtitle: "a & b",
        badge: "<script>",
      },
    ],
  });
  assert.doesNotMatch(escaped, /<img src=x/);
  assert.doesNotMatch(escaped, /<script>/);
  assert.match(escaped, /&lt;img src=x onerror=alert\(1\)&gt;/);

  const escapedQuery = renderSearchablePickerMarkup({
    title: "XSS <check>",
    query: '" onfocus="alert(1)',
    items: pickerItems,
  });
  assert.doesNotMatch(escapedQuery, /onfocus="alert\(1\)"/);
  assert.match(escapedQuery, /value="&quot; onfocus=&quot;alert\(1\)"/);
});

test("filterPickerItems: preserves order and ignores surrounding whitespace", () => {
  const filtered = filterPickerItems(pickerItems, "  openai  ");
  assert.deepEqual(
    filtered.map((item) => item.id),
    ["gpt"],
  );
  assert.deepEqual(
    filterPickerItems(pickerItems, "").map((item) => item.id),
    ["gpt", "claude", "local"],
  );
});

// --- mounted picker interactions --------------------------------------------

test("mountSearchablePicker: live filter and keyboard selection", () => {
  const { document, window, restore } = setupDom('<div id="picker"></div>');
  try {
    const container = document.querySelector("#picker");
    const selected = [];
    picker.mountSearchablePicker(container, {
      title: "Models",
      emptyText: "No models",
      items: pickerItems,
      onSelect: (item, event) => selected.push({ id: item.id, type: event.type }),
    });

    const input = container.querySelector("[data-picker-search]");
    input.value = "o";
    input.dispatchEvent(new window.Event("input", { bubbles: true }));
    // GPT-5 (OpenAI), Claude Sonnet (Anthropic? no 'o'? yes Anthropic has no o? actually Anthropic has o), Local Ollama
    assert.ok(container.querySelectorAll('[role="option"]').length >= 2);

    input.value = "offline";
    input.dispatchEvent(new window.Event("input", { bubbles: true }));
    let options = container.querySelectorAll('[role="option"]');
    assert.equal(options.length, 1);
    assert.match(options[0].textContent, /Local Ollama/);

    container
      .querySelector("[data-picker-root]")
      .dispatchEvent(
        new window.KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }),
      );
    assert.deepEqual(selected, [{ id: "local", type: "keydown" }]);
  } finally {
    restore();
  }
});

test("mountSearchablePicker: ArrowDown updates active option and Escape clears search", () => {
  const { document, window, restore } = setupDom('<div id="picker"></div>');
  try {
    const container = document.querySelector("#picker");
    const selected = [];
    picker.mountSearchablePicker(container, {
      title: "Models",
      items: pickerItems,
      onSelect: (item) => selected.push(item.id),
    });

    const root = container.querySelector("[data-picker-root]");
    root.dispatchEvent(
      new window.KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }),
    );
    root.dispatchEvent(
      new window.KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }),
    );
    assert.deepEqual(selected, ["claude"]);

    const input = container.querySelector("[data-picker-search]");
    input.value = "claude";
    input.dispatchEvent(new window.Event("input", { bubbles: true }));
    root.dispatchEvent(
      new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    assert.equal(input.value, "");
    assert.equal(container.querySelectorAll('[role="option"]').length, 3);
  } finally {
    restore();
  }
});

// --- floating surface lifecycle ---------------------------------------------

test("openFloatingSurface: mutual exclusion, fixed positioning, escape focus return", () => {
  const { document, window, restore } = setupDom(`
    <button id="anchor-a">A</button>
    <div id="surface-a" hidden></div>
    <button id="anchor-b">B</button>
    <div id="surface-b" hidden></div>
  `);
  try {
    Object.defineProperty(window, "innerWidth", { value: 1000, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });

    const anchorA = document.querySelector("#anchor-a");
    const surfaceA = document.querySelector("#surface-a");
    const anchorB = document.querySelector("#anchor-b");
    const surfaceB = document.querySelector("#surface-b");

    const rect = (left, top, width, height) => ({
      left,
      top,
      right: left + width,
      bottom: top + height,
      width,
      height,
      x: left,
      y: top,
      toJSON() {},
    });
    anchorA.getBoundingClientRect = () => rect(900, 100, 80, 30);
    anchorB.getBoundingClientRect = () => rect(40, 700, 80, 30);
    surfaceA.getBoundingClientRect = () => rect(0, 0, 300, 200);
    surfaceB.getBoundingClientRect = () => rect(0, 0, 200, 120);

    anchorA.focus();
    const first = floating.openFloatingSurface({ anchor: anchorA, surface: surfaceA });
    assert.equal(first.isOpen, true);
    assert.equal(surfaceA.hidden, false);
    assert.equal(surfaceA.style.position, "fixed");
    assert.equal(surfaceA.style.zIndex, "var(--z-popover, 200)");
    assert.equal(surfaceA.style.overflowY, "auto");
    assert.equal(surfaceA.style.left, "692px");
    assert.equal(surfaceA.dataset.placement, "bottom-start");

    const second = floating.openFloatingSurface({ anchor: anchorB, surface: surfaceB });
    assert.equal(surfaceA.hidden, true, "opening a second surface closes the first");
    assert.equal(first.isOpen, false);
    assert.equal(surfaceB.hidden, false);
    assert.equal(surfaceB.dataset.placement, "top-start");

    second.surface.dispatchEvent(new window.MouseEvent("mousedown", { bubbles: true }));
    anchorB.focus();
    document.dispatchEvent(
      new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    assert.equal(surfaceB.hidden, true);
    assert.equal(second.isOpen, false);
    assert.equal(document.activeElement, anchorB, "Escape returns focus to anchor");

    floating.openFloatingSurface({ anchor: anchorA, surface: surfaceA });
    document.body.dispatchEvent(new window.MouseEvent("mousedown", { bubbles: true }));
    assert.equal(surfaceA.hidden, true, "outside click closes floating surface");
  } finally {
    restore();
  }
});

// --- ModalStack --------------------------------------------------------------

test("ModalStack: nested modal z-index, Escape closes top layer, focus restored", () => {
  const { document, window, restore } = setupDom(`
    <button id="trigger">Open onboarding</button>
    <div id="layer-0" hidden>
      <div class="modal-card" role="dialog">
        <button id="connect">Connect a provider</button>
        <button id="skip">Skip</button>
      </div>
    </div>
    <div id="layer-1" hidden>
      <div class="modal-card" role="dialog">
        <button id="save">Save</button>
        <button id="cancel">Cancel</button>
      </div>
    </div>
  `);
  try {
    const trigger = document.querySelector("#trigger");
    const layer0 = document.querySelector("#layer-0");
    const layer1 = document.querySelector("#layer-1");
    const connect = document.querySelector("#connect");
    const save = document.querySelector("#save");
    const cancel = document.querySelector("#cancel");

    trigger.focus();
    const stack = new modal.ModalStack(document);
    stack.push({ element: layer0 });

    assert.equal(layer0.hidden, false);
    assert.equal(layer0.style.zIndex, "var(--z-modal, 300)");
    assert.equal(document.activeElement, connect, "first focusable in layer 0 receives focus");

    stack.push({ element: layer1 });
    assert.equal(layer1.hidden, false);
    assert.equal(layer1.style.zIndex, "var(--z-nested-modal, 400)");
    assert.equal(stack.size, 2);
    assert.equal(document.activeElement, save);

    // Focus trap cycles inside the top layer.
    cancel.focus();
    document.dispatchEvent(
      new window.KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }),
    );
    assert.equal(document.activeElement, save, "Tab wraps from last to first");
    save.focus();
    document.dispatchEvent(
      new window.KeyboardEvent("keydown", {
        key: "Tab",
        shiftKey: true,
        bubbles: true,
        cancelable: true,
      }),
    );
    assert.equal(document.activeElement, cancel, "Shift+Tab wraps from first to last");

    // Escape closes only the nested layer and restores focus to layer 0.
    document.dispatchEvent(
      new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    assert.equal(layer1.hidden, true);
    assert.equal(layer0.hidden, false);
    assert.equal(stack.size, 1);
    assert.equal(document.activeElement, connect, "focus returns to layer 0 trigger");

    // Closing the last layer restores focus to the page trigger.
    document.dispatchEvent(
      new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    assert.equal(layer0.hidden, true);
    assert.equal(stack.size, 0);
    assert.equal(document.activeElement, trigger);
  } finally {
    restore();
  }
});

test("ModalStack: backdrop click respects dismissible flag", () => {
  const { document, window, restore } = setupDom(`
    <div id="modal-a" hidden><div class="modal-card" role="dialog"><button id="a1">A</button></div></div>
    <div id="modal-b" hidden><div class="modal-card" role="dialog"><button id="b1">B</button></div></div>
  `);
  try {
    const modalA = document.querySelector("#modal-a");
    const modalB = document.querySelector("#modal-b");
    const stack = new modal.ModalStack(document);

    const layerA = stack.push({ element: modalA, dismissible: false });
    modalA.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
    assert.equal(stack.size, 1, "non-dismissible backdrop click is ignored");
    assert.equal(layerA.element.hidden, false);

    document.dispatchEvent(
      new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    assert.equal(stack.size, 1, "non-dismissible Escape is ignored");

    const layerB = stack.push({ element: modalB });
    modalB.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
    assert.equal(stack.size, 1);
    assert.equal(layerA.element.hidden, false);
    assert.equal(layerB.element.hidden, true, "dismissible top backdrop click closes it");

    stack.push({ element: modalB });
    modalB.querySelector(".modal-card").dispatchEvent(
      new window.MouseEvent("click", { bubbles: true }),
    );
    assert.equal(stack.size, 2, "click inside dialog does not close backdrop");
    stack.closeAll();
    assert.equal(stack.size, 0);
  } finally {
    restore();
  }
});

// --- AppShellController ------------------------------------------------------

test("AppShellController: switches sections and keeps sidebar visible", () => {
  const { document, window, restore } = setupDom(`
    <div id="app">
      <aside id="sidebar"><nav>Navigation</nav></aside>
      <main>
        <div id="main-views">
          <section data-shell-view="chat" hidden>Chat view</section>
          <section data-shell-view="settings" hidden>Settings view</section>
        </div>
      </main>
    </div>
  `);
  try {
    const sidebar = document.querySelector("#sidebar");
    const chat = document.querySelector('[data-shell-view="chat"]');
    const settings = document.querySelector('[data-shell-view="settings"]');

    const shell = new appShell.AppShellController({ root: document, initialView: "chat" });
    assert.equal(chat.hidden, false);
    assert.equal(settings.hidden, true);
    assert.equal(sidebar.hidden, false);
    assert.equal(shell.main.contains(shell.views), true);
    assert.equal(shell.views.id, "main-views");
    assert.equal(shell.activeView, "chat");

    sidebar.hidden = true;
    sidebar.setAttribute("aria-hidden", "true");
    shell.show("settings");
    assert.equal(shell.activeView, "settings");
    assert.equal(settings.hidden, false);
    assert.equal(chat.hidden, true);
    assert.equal(sidebar.hidden, false, "sidebar stays visible after view switch");
    assert.equal(sidebar.hasAttribute("aria-hidden"), false);
    assert.equal(window.document.querySelector("#sidebar"), sidebar);

    shell.show("models");
    const models = document.querySelector('section[data-shell-view="models"]');
    assert.ok(models, "missing shell sections are created inside #main-views");
    assert.equal(shell.views.contains(models), true);
    assert.equal(models.hidden, false);
    assert.equal(settings.hidden, true);
  } finally {
    restore();
  }
});
