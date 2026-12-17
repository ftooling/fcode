// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

function readJson(rel) {
  const url = new URL(rel, import.meta.url);
  return JSON.parse(readFileSync(url, "utf8"));
}

const brandCopy = readJson("../../../shared/brand-copy.json");
const en = readJson("../src/i18n/en.json");
const tr = readJson("../src/i18n/tr.json");

const enBrand = brandCopy.locales.en;
const trBrand = brandCopy.locales.tr;

function placeholders(value) {
  return [...String(value).matchAll(/\{([^{}]+)\}/g)]
    .map((match) => match[1])
    .sort();
}

function resolve(locale, key) {
  const shared = brandCopy.locales[locale] ?? {};
  const base = locale === "tr" ? tr : en;
  const fallback = en;
  if (key in shared) return shared[key];
  if (key in base) return base[key];
  return fallback[key];
}

test("brand copy has en and tr locales with identical key sets", () => {
  const enKeys = Object.keys(enBrand).sort();
  const trKeys = Object.keys(trBrand).sort();
  assert.deepEqual(enKeys, trKeys);
  assert.ok(enKeys.length > 0, "brand copy must not be empty");
});

test("brand copy values are non-empty and placeholders match", () => {
  for (const key of Object.keys(enBrand)) {
    for (const [locale, dict] of [
      ["en", enBrand],
      ["tr", trBrand],
    ]) {
      assert.equal(typeof dict[key], "string", `${locale}.${key} must be string`);
      assert.ok(dict[key].trim().length > 0, `${locale}.${key} must not be empty`);
    }
    assert.deepEqual(
      placeholders(enBrand[key]),
      placeholders(trBrand[key]),
      `placeholder mismatch for ${key}`,
    );
  }
});

test("shared brand keys resolve cleanly via merged lookup", () => {
  for (const locale of ["en", "tr"]) {
    for (const key of Object.keys(enBrand)) {
      const value = resolve(locale, key);
      assert.equal(typeof value, "string", `${locale}.${key} must resolve`);
      assert.ok(value.trim().length > 0, `${locale}.${key} must not resolve empty`);
      // Shared brand copy takes precedence over base dictionaries.
      assert.equal(value, brandCopy.locales[locale][key]);
    }
  }
});

test("brand tagline matches canonical copy", () => {
  assert.equal(enBrand["brand.tagline"], "Native Rust coding-agent harness");
  assert.equal(trBrand["brand.tagline"], "Yerel Rust kodlama ajanı altyapısı");
});

test("brand copy contains no personal provider names", () => {
  const forbidden = ["vultr", "arcehub", "xingchi", "posthog", "localhost:4318"];
  const lower = JSON.stringify(brandCopy).toLowerCase();
  for (const needle of forbidden) {
    assert.ok(!lower.includes(needle), `brand copy must not contain ${needle}`);
  }
});

test("shared nav/mode/chrome keys align with base dictionaries where present", () => {
  // Keys that exist in both base and brand copy must match the canonical brand value
  // after merge precedence (brand wins). This ensures no drift.
  const overlap = Object.keys(enBrand).filter((k) => k in en);
  for (const key of overlap) {
    assert.equal(resolve("en", key), enBrand[key]);
    assert.equal(resolve("tr", key), trBrand[key]);
  }
  // And the base dictionaries still exist / are loadable (sanity).
  assert.ok(Object.keys(en).length >= 100);
  assert.ok(Object.keys(tr).length >= 100);
});
