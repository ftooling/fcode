// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";

const root = path.resolve(import.meta.dirname, "..");

test("working indicator uses i18n and pauses on document.hidden", () => {
  const source = fs.readFileSync(path.join(root, "src/components/working.ts"), "utf8");
  assert.ok(!source.includes("`Working · ${label}`"), "working.ts must not hardcode English Working label");
  assert.ok(source.includes('t("composer.working"'), "working.ts must use composer.working translation");
  assert.ok(source.includes("visibilitychange"), "working.ts must listen for visibilitychange");
  assert.ok(source.includes("document.hidden"), "working.ts must pause timer when hidden");
});

test("multi-repo branch badge and permission mode pill are localized", () => {
  const chrome = fs.readFileSync(path.join(root, "src/components/shell-chrome.ts"), "utf8");
  assert.ok(!chrome.includes("git repos ▾"), "shell-chrome.ts must not hardcode 'git repos ▾'");
  assert.ok(chrome.includes('t("repos.count"'), "shell-chrome.ts must localize repo count");
  assert.ok(chrome.includes('t("repos.none"'), "shell-chrome.ts must localize no-repo state");
  assert.ok(chrome.includes("modeLabel(state.permissionMode)"), "permission pill must display localized label");
});

test("EN and TR locales include repo count and mode labels", () => {
  const en = JSON.parse(fs.readFileSync(path.join(root, "src/i18n/en.json"), "utf8"));
  const tr = JSON.parse(fs.readFileSync(path.join(root, "src/i18n/tr.json"), "utf8"));
  for (const key of [
    "repos.count",
    "repos.none",
    "mode.ask.label",
    "mode.plan.label",
    "mode.auto-edit.label",
    "mode.swarm-auto.label",
  ]) {
    assert.ok(en[key], `missing EN key ${key}`);
    assert.ok(tr[key], `missing TR key ${key}`);
  }
});

test("animations CSS pauses infinite animations when window is hidden", () => {
  const css = fs.readFileSync(path.join(root, "src/styles/animations.css"), "utf8");
  assert.ok(css.includes("body.window-hidden *"), "animations.css must pause animations on body.window-hidden");
  assert.ok(css.includes("animation-play-state: paused"), "animations.css must pause animation-play-state");
});

test("visibility return invalidates cached repo confirmations and browser version tracks package.json", () => {
  const mainTs = fs.readFileSync(path.join(root, "src/main.ts"), "utf8");
  assert.ok(
    mainTs.includes("if (wasHidden && !hidden)") && mainTs.includes("invalidateActiveRepoConfirmations()"),
    "main.ts must invalidate cached repo confirmations when returning from hidden state",
  );
  const clientTs = fs.readFileSync(path.join(root, "src/api/client.ts"), "utf8");
  assert.ok(
    clientTs.includes("desktopPkg.version"),
    "client.ts must derive browser-mode version from package.json",
  );
});
