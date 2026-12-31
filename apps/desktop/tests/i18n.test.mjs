// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const desktopRoot = new URL("..", import.meta.url);
const require = createRequire(new URL("package.json", desktopRoot).href);
const ts = require("typescript");

function readDictionary(name) {
  const url = new URL(`../src/i18n/${name}.json`, import.meta.url);
  return JSON.parse(readFileSync(url, "utf8"));
}

const brandCopy = JSON.parse(
  readFileSync(new URL("../../../shared/brand-copy.json", import.meta.url), "utf8"),
);
const en = readDictionary("en");
const tr = readDictionary("tr");
const fa = readDictionary("fa");

const enMerged = { ...en, ...brandCopy.locales.en };
const enKeys = Object.keys(en).sort();
const trKeys = Object.keys(tr).sort();
const faKeys = Object.keys(fa).sort();

function placeholders(value) {
  return [...String(value).matchAll(/\{([^{}]+)\}/g)]
    .map((match) => match[1])
    .sort();
}

function createStorage(initial = {}) {
  const values = new Map(Object.entries(initial));
  return {
    getItem: (key) => (values.has(key) ? values.get(key) : null),
    setItem: (key, value) => {
      values.set(key, String(value));
    },
    removeItem: (key) => {
      values.delete(key);
    },
  };
}

function loadI18nModule({ initialLocale = null } = {}) {
  const source = readFileSync(new URL("../src/i18n/index.ts", import.meta.url), "utf8");
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.ESNext,
    },
    fileName: "src/i18n/index.ts",
  });

  const stubs = {
    "../../../../shared/brand-copy.json": brandCopy,
    "./en.json": en,
    "./tr.json": tr,
    "./fa.json": fa,
  };

  const transformed = outputText
    .replace(/import\s+([A-Za-z_$][\w$]*)\s+from\s+["']([^"']+)["'];?/g, (_, name, spec) => {
      return `const ${name} = stubs[${JSON.stringify(spec)}];`;
    })
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\s)/g, "")
    .replace(/export\s*\{[^}]*\};?/g, "")
    .replace(/\bimport\.meta\b/g, "({ env: { DEV: false } })");

  const storage = createStorage(initialLocale ? { "fcode-locale": initialLocale } : {});
  const documentStub = { documentElement: { lang: "", dir: "" } };

  const previousDocument = globalThis.document;
  const previousStorage = globalThis.localStorage;
  Object.defineProperty(globalThis, "document", { value: documentStub, configurable: true, writable: true });
  Object.defineProperty(globalThis, "localStorage", { value: storage, configurable: true, writable: true });

  const restore = () => {
    Object.defineProperty(globalThis, "document", { value: previousDocument, configurable: true, writable: true });
    Object.defineProperty(globalThis, "localStorage", { value: previousStorage, configurable: true, writable: true });
  };

  const factory = new Function(
    "stubs",
    `"use strict";\n${transformed}\nreturn { LOCALE_OPTIONS, isLocale, getLocale, getLocaleDirection, setLocale, t };`,
  );
  const mod = factory(stubs);
  return { mod, storage, documentStub, restore };
}

test("en and tr have exact key parity", () => {
  assert.deepEqual(enKeys, trKeys);
});

test("both dictionaries contain at least 120 keys", () => {
  assert.ok(
    enKeys.length >= 120,
    `expected at least 120 keys, got ${enKeys.length}`,
  );
});

test("no empty values in either dictionary", () => {
  for (const [name, dictionary] of [
    ["en", en],
    ["tr", tr],
  ]) {
    for (const key of enKeys) {
      const value = dictionary[key];
      assert.equal(
        typeof value,
        "string",
        `${name}.${key} must be a string`,
      );
      assert.ok(
        value.trim().length > 0,
        `${name}.${key} must not be empty`,
      );
    }
  }
});

test("placeholder sets match per key between en and tr", () => {
  for (const key of enKeys) {
    assert.deepEqual(
      placeholders(en[key]),
      placeholders(tr[key]),
      `placeholder mismatch for key: ${key}`,
    );
  }
});

test("fa dictionary contains only known keys, non-empty Persian strings, and matching placeholders", () => {
  assert.ok(faKeys.length > 0, "fa dictionary must not be empty");
  for (const key of faKeys) {
    assert.ok(key in enMerged, `unknown fa key not present in en.json or brand-copy.json: ${key}`);
    const value = fa[key];
    assert.equal(typeof value, "string", `fa.${key} must be a string`);
    assert.ok(value.trim().length > 0, `fa.${key} must not be empty`);
    assert.ok(!/[\u064A\u0643]/.test(value), `fa.${key} should use Persian U+06CC/U+06A9 instead of Arabic U+064A/U+0643`);
    assert.deepEqual(
      placeholders(enMerged[key]),
      placeholders(value),
      `placeholder mismatch for fa key: ${key}`,
    );
  }
});

test("fa is registered in LOCALE_OPTIONS with rtl direction and native label", () => {
  const { mod, restore } = loadI18nModule();
  try {
    assert.deepEqual(
      mod.LOCALE_OPTIONS.map((opt) => ({ code: opt.code, label: opt.label, dir: opt.dir })),
      [
        { code: "en", label: "English", dir: "ltr" },
        { code: "tr", label: "Türkçe", dir: "ltr" },
        { code: "fa", label: "\u0641\u0627\u0631\u0633\u06CC", dir: "rtl" },
      ],
    );
    assert.equal(mod.isLocale("en"), true);
    assert.equal(mod.isLocale("tr"), true);
    assert.equal(mod.isLocale("fa"), true);
    assert.equal(mod.isLocale("de"), false);
    assert.equal(mod.isLocale(null), false);
    assert.equal(mod.isLocale(""), false);
    assert.equal(mod.getLocaleDirection("en"), "ltr");
    assert.equal(mod.getLocaleDirection("tr"), "ltr");
    assert.equal(mod.getLocaleDirection("fa"), "rtl");
  } finally {
    restore();
  }
});

test("setLocale updates document lang and dir for en, tr, and fa", () => {
  const { mod, storage, documentStub, restore } = loadI18nModule();
  try {
    assert.equal(mod.getLocale(), "en");
    assert.equal(documentStub.documentElement.lang, "en");
    assert.equal(documentStub.documentElement.dir, "ltr");

    mod.setLocale("fa");
    assert.equal(mod.getLocale(), "fa");
    assert.equal(documentStub.documentElement.lang, "fa");
    assert.equal(documentStub.documentElement.dir, "rtl");
    assert.equal(storage.getItem("fcode-locale"), "fa");

    mod.setLocale("tr", false);
    assert.equal(mod.getLocale(), "tr");
    assert.equal(documentStub.documentElement.lang, "tr");
    assert.equal(documentStub.documentElement.dir, "ltr");
    assert.equal(storage.getItem("fcode-locale"), "fa");

    mod.setLocale("en");
    assert.equal(documentStub.documentElement.lang, "en");
    assert.equal(documentStub.documentElement.dir, "ltr");
    assert.equal(storage.getItem("fcode-locale"), "en");
  } finally {
    restore();
  }
});

test("initial stored fa locale applies lang=fa and dir=rtl on load", () => {
  const { mod, documentStub, restore } = loadI18nModule({ initialLocale: "fa" });
  try {
    assert.equal(mod.getLocale(), "fa");
    assert.equal(documentStub.documentElement.lang, "fa");
    assert.equal(documentStub.documentElement.dir, "rtl");
  } finally {
    restore();
  }
});

test("t resolves translated fa keys and falls back to English for missing keys", () => {
  const { mod, restore } = loadI18nModule({ initialLocale: "fa" });
  try {
    const missingKey = enKeys.find((key) => !(key in fa));
    assert.ok(missingKey, "expected at least one key absent from fa.json for fallback coverage");
    const expectedEn = brandCopy.locales.en[missingKey] ?? en[missingKey];
    assert.equal(mod.t(missingKey), expectedEn);
    assert.equal(mod.t("settings.title"), fa["settings.title"]);
    assert.equal(mod.t("error.notFound", { name: "foo" }), fa["error.notFound"].replace("{name}", "foo"));
    assert.equal(mod.t("nonexistent.key.for.test"), "nonexistent.key.for.test");
  } finally {
    restore();
  }
});

test("settings and onboarding language pickers render from LOCALE_OPTIONS", () => {
  const settingsView = readFileSync(new URL("../src/components/settings-view.ts", import.meta.url), "utf8");
  const onboarding = readFileSync(new URL("../src/components/onboarding-wizard.ts", import.meta.url), "utf8");
  assert.ok(settingsView.includes("LOCALE_OPTIONS.map"), "settings-view.ts must render language buttons from LOCALE_OPTIONS");
  assert.ok(onboarding.includes("LOCALE_OPTIONS.map"), "onboarding-wizard.ts must render language buttons from LOCALE_OPTIONS");
});

test("code, tool output, approval args, diffs, daemon logs, and markdown previews stay LTR in RTL mode", () => {
  const chatCss = readFileSync(new URL("../src/styles/chat.css", import.meta.url), "utf8");
  const composerCss = readFileSync(new URL("../src/styles/composer.css", import.meta.url), "utf8");
  const inspectorCss = readFileSync(new URL("../src/styles/inspector.css", import.meta.url), "utf8");
  const layoutCss = readFileSync(new URL("../src/styles/layout.css", import.meta.url), "utf8");
  const panelsCss = readFileSync(new URL("../src/styles/v14-panels.css", import.meta.url), "utf8");

  assert.match(chatCss, /\.message-body code \{[^}]*direction:\s*ltr;[^}]*unicode-bidi:\s*isolate;/);
  assert.match(chatCss, /\.message-body pre \{[^}]*direction:\s*ltr;[^}]*text-align:\s*left;/);
  assert.match(chatCss, /\.message-body \.code-block pre \{[^}]*direction:\s*ltr;[^}]*text-align:\s*left;/);
  assert.match(chatCss, /\.tool-output \{[^}]*direction:\s*ltr;[^}]*text-align:\s*left;/);
  assert.match(composerCss, /\.approval-args \{[^}]*direction:\s*ltr;[^}]*text-align:\s*left;/);
  assert.match(inspectorCss, /\.diff-view \{[^}]*direction:\s*ltr;[^}]*text-align:\s*left;/);
  assert.match(inspectorCss, /\.diff-line \{[^}]*direction:\s*ltr;[^}]*text-align:\s*left;/);
  assert.match(inspectorCss, /\.diff-split \{[^}]*direction:\s*ltr;/);
  assert.match(layoutCss, /\.daemon-log \{[^}]*direction:\s*ltr;[^}]*text-align:\s*left;/);
  assert.match(panelsCss, /\.markdown-body \{[^}]*direction:\s*ltr;[^}]*text-align:\s*left;/);
  assert.match(panelsCss, /\.markdown-body code \{[^}]*direction:\s*ltr;[^}]*unicode-bidi:\s*isolate;/);
  assert.match(panelsCss, /\.markdown-body pre \{[^}]*direction:\s*ltr;[^}]*text-align:\s*left;/);
  assert.match(panelsCss, /\.markdown-body pre code \{[^}]*unicode-bidi:\s*normal;/);
});

test("native restore-state locale filter accepts en, tr, and fa", () => {
  const libRs = readFileSync(new URL("../src-tauri/src/lib.rs", import.meta.url), "utf8");
  assert.match(libRs, /matches!\(\*value,\s*"en"\s*\|\s*"tr"\s*\|\s*"fa"\)/);
});

test("tray keys have full parity across en, tr, and fa with matching indicators and placeholders", () => {
  const trayKeys = enKeys.filter((key) => key.startsWith("tray."));
  assert.ok(trayKeys.length >= 20, `expected at least 20 tray keys, got ${trayKeys.length}`);
  for (const key of trayKeys) {
    assert.ok(key in tr, `missing tr tray key: ${key}`);
    assert.ok(key in fa, `missing fa tray key: ${key}`);
    assert.deepEqual(placeholders(en[key]), placeholders(tr[key]), `tr placeholder mismatch for ${key}`);
    assert.deepEqual(placeholders(en[key]), placeholders(fa[key]), `fa placeholder mismatch for ${key}`);
    assert.ok(!/[\u064A\u0643]/.test(fa[key]), `fa.${key} should use Persian U+06CC/U+06A9 instead of Arabic U+064A/U+0643`);
  }
  for (const key of ["tray.status.running", "tray.status.awaitingApproval", "tray.status.idle"]) {
    const indicator = en[key].slice(0, 1);
    assert.ok(tr[key].startsWith(indicator), `tr.${key} must keep indicator`);
    assert.ok(fa[key].startsWith(indicator), `fa.${key} must keep indicator`);
  }
});
