// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Проверки интерфейса управления провайдерами: кнопку удаления видят только
// записи с source = custom, а публичный список обязан помечать источник.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (rel) => readFileSync(new URL(rel, import.meta.url), "utf8");
const settingsView = read("../src/components/settings-view.ts");
const actionsSettings = read("../src/state/actions-settings.ts");
const admin = read("../src/components/inspector-and-admin.ts");
const shellEvents = read("../src/components/shell-events.ts");

test("delete button is rendered only for custom providers", () => {
  assert.match(settingsView, /\$\{source === "custom" \? `<button type="button" class="icon-button small" data-action="delete-provider"/);
  assert.doesNotMatch(settingsView, /\$\{source === "builtin" \? "" : `<button type="button" class="icon-button small" data-action="delete-provider"/);
});

test("public provider list gains explicit source markers", () => {
  assert.match(actionsSettings, /providers\.builtin \?\? \[\]\)\.map\(\(item: Json\) => \(\{ source: "builtin", \.\.\.item \}\)\)/);
  assert.match(actionsSettings, /providers\.custom \?\? \[\]\)\.map\(\(item: Json\) => \(\{ source: "custom", \.\.\.item \}\)\)/);
});

test("settings shell handles delete-provider clicks", () => {
  assert.match(shellEvents, /action === "delete-provider"/);
  assert.match(shellEvents, /apiDelete\(`\/api\/v1\/providers\/\$\{encodeURIComponent\(pid\)\}`\)/);
});

test("delete-provider action calls the daemon and refreshes lists", () => {
  assert.match(admin, /action === "delete-provider"/);
  assert.match(admin, /apiDelete\(`\/api\/v1\/providers\/\$\{encodeURIComponent\(pid\)\}`\)/);
  assert.match(admin, /await loadProvidersManage\(\)/);
});
