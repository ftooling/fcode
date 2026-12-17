// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

function readDictionary(name) {
  const url = new URL(`../src/i18n/${name}.json`, import.meta.url);
  return JSON.parse(readFileSync(url, "utf8"));
}

const en = readDictionary("en");
const tr = readDictionary("tr");

const enKeys = Object.keys(en).sort();
const trKeys = Object.keys(tr).sort();

function placeholders(value) {
  return [...String(value).matchAll(/\{([^{}]+)\}/g)]
    .map((match) => match[1])
    .sort();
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
