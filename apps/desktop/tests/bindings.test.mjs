// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync, existsSync } from "node:fs";

test("generated specta bindings expose the daemon and pty commands", () => {
  const path = new URL("../src/bindings.ts", import.meta.url);
  assert.ok(existsSync(path), "pnpm tauri command generation must produce src/bindings.ts");
  const text = readFileSync(path, "utf8");
  for (const command of ["daemonHealth", "daemonGet", "daemonPost", "daemonPut", "daemonPatch", "daemonDelete", "workspaceInfo", "setWorkspace", "spawnShell", "writeShell", "listFiles", "addCustomProvider", "openConfigPath"]) {
    assert.ok(text.includes(command), `missing ${command}`);
  }
});
