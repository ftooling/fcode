// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Regression guard for the shipped Tauri CSP: pasted/dropped image attachments
// are rendered from data:/blob: URLs and markdown images from http(s):// URLs.
// If img-src drops any of those schemes the production WebView blocks them.

import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";

const config = JSON.parse(
  readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"),
);

function directive(csp, name) {
  const found = csp
    .split(";")
    .map((part) => part.trim())
    .find((part) => part === name || part.startsWith(`${name} `));
  return found ? found.split(/\s+/).slice(1) : [];
}

test("tauri img-src allows local attachment previews and markdown images", () => {
  const csp = config.app?.security?.csp ?? "";
  assert.ok(csp, "app.security.csp must be set");
  const img = directive(csp, "img-src");
  for (const source of ["'self'", "data:", "blob:", "https:", "http:"]) {
    assert.ok(img.includes(source), `img-src must include ${source}: ${csp}`);
  }
  assert.ok(directive(csp, "default-src").includes("'self'"));
  assert.ok(!directive(csp, "default-src").includes("data:"));
  assert.ok(!csp.includes("'unsafe-eval'"));
});
