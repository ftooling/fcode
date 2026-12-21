// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { test } from "node:test";
import assert from "node:assert/strict";
import { camelCase, parseRustCommands, parseBindings } from "./check-bindings-drift.mjs";

test("camelCase converts snake_case command parameters", () => {
  assert.equal(camelCase("api_key_env"), "apiKeyEnv");
  assert.equal(camelCase("branch"), "branch");
});

test("parseRustCommands excludes injected state and app handles", () => {
  const source = `
    #[tauri::command]
    #[specta::specta]
    async fn demo_cmd(state: State<'_, DesktopState>, api_key_env: String, app: AppHandle) -> Result<String, String> {}
    fn specta_builder() {
      .commands(collect_commands![
        demo_cmd,
      ])
    }
  `;
  const parsed = parseRustCommands(source);
  assert.deepEqual(parsed.get("demo_cmd"), ["apiKeyEnv"]);
});

test("parseBindings extracts command names and parameter lists", () => {
  const source = `export const commands = {
async demoCmd(apiKeyEnv: string) : Promise<Result<string, string>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("demo_cmd", { apiKeyEnv }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
}
}

/** user-defined events **/`;
  const parsed = parseBindings(source);
  assert.deepEqual(parsed.get("demoCmd"), ["apiKeyEnv"]);
});
