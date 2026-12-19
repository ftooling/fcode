// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { defineConfig } from "playwright/test";
import { fileURLToPath } from "node:url";

const websiteRoot = fileURLToPath(new URL("..", import.meta.url));

export default defineConfig({
  testDir: ".",
  timeout: 60_000,
  expect: { timeout: 8_000 },
  fullyParallel: false,
  workers: 1,
  reporter: [["list"]],
  use: {
    baseURL: "http://127.0.0.1:4174",
    trace: "off",
    screenshot: "only-on-failure",
  },
  webServer: {
    command: "pnpm exec vitepress preview --port 4174 --strictPort",
    cwd: websiteRoot,
    url: "http://127.0.0.1:4174/fcode/",
    reuseExistingServer: !process.env.CI,
    timeout: 30_000,
  },
});
