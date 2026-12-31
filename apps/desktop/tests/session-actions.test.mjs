// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Session-control checks: tree markup, handlers, and dictionary keys must stay
// consistent with each other.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (rel) => readFileSync(new URL(rel, import.meta.url), "utf8");
const tree = read("../src/components/project-tree.ts");
const shellEvents = read("../src/components/shell-events.ts");
const modals = read("../src/components/modals.ts");
const actions = read("../src/state/actions-session.ts");
const menus = read("../src/components/context-menus.ts");
const en = JSON.parse(read("../src/i18n/en.json"));
const tr = JSON.parse(read("../src/i18n/tr.json"));

test("session rows expose rename and menu controls", () => {
  assert.match(tree, /data-session-rename/);
  assert.match(tree, /data-session-menu/);
  assert.match(tree, /data-session-node/);
});

test("tree handlers open the rename dialog and the session menu", () => {
  assert.match(shellEvents, /openRenameSessionDialog\(/);
  assert.match(shellEvents, /openSessionContextMenu\(/);
});

test("session menu deletes through the session action", () => {
  assert.match(menus, /deleteSession/);
  assert.match(menus, /session\.deleteConfirmTitle/);
  assert.match(menus, /session\.deleteConfirmMessage/);
});

test("rename modal and session actions exist", () => {
  assert.match(modals, /showRenameSessionModal/);
  assert.match(actions, /export async function renameSession/);
  assert.match(actions, /export async function deleteSession/);
});

test("session control keys exist in both locales", () => {
  for (const key of ["session.rename", "session.delete", "session.deleteConfirmTitle", "session.deleteConfirmMessage", "session.deleted", "session.menu"]) {
    assert.ok(en[key]?.trim(), `en missing ${key}`);
    assert.ok(tr[key]?.trim(), `tr missing ${key}`);
  }
});

test("skill tool calls keep the skill name target and summary copy", () => {
  assert.match(actions, /args\.name/);
  assert.ok(en["chat.loadedSkillsSummary"]?.trim(), "en missing chat.loadedSkillsSummary");
  assert.ok(tr["chat.loadedSkillsSummary"]?.trim(), "tr missing chat.loadedSkillsSummary");
});
