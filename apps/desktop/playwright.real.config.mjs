// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
import { defineConfig } from "playwright/test";

export default defineConfig({
  testDir: "./e2e",
  testMatch: /real-daemon\.spec\.mjs/,
  timeout: 60_000,
  expect: { timeout: 8_000 },
  fullyParallel: false,
  workers: 1,
  reporter: [["list"]],
  use: { trace: "off", screenshot: "only-on-failure" },
  // Deliberately no `webServer` block here: real-daemon.spec.mjs launches its
  // OWN real fcode-daemon plus an HTTP server bound on 127.0.0.1:0 in beforeAll.
});
