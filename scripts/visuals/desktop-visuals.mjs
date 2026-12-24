// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Deterministic Desktop screenshots from the production bundle on a neutral
// `acme-api` fixture. Designed for GitHub Actions runners (zero personal paths
// or local host data); outputs are uploaded by `.github/workflows/visuals.yml`.

import { createServer } from "node:http";
import { createRequire } from "node:module";
import { mkdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { mockDaemon } from "../../apps/desktop/e2e/mock-daemon.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const distDir = path.join(root, "apps/desktop/dist");
const outDir = path.resolve(process.argv[2] ?? path.join(root, "assets/demo"));
mkdirSync(outDir, { recursive: true });
const require = createRequire(path.join(root, "apps/desktop/package.json"));
const { chromium } = require("playwright");

const SESSION_ID = "019b0000-0000-7000-8000-000000000001";
const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ico": "image/x-icon",
  ".woff2": "font/woff2",
  ".wasm": "application/wasm",
};

function startStaticServer() {
  return createServer((req, res) => {
    const urlPath = decodeURIComponent((req.url || "/").split("?")[0] || "/");
    const requested = path.resolve(distDir, `.${urlPath === "/" ? "/index.html" : urlPath}`);
    const safePath = requested.startsWith(distDir) ? requested : path.join(distDir, "index.html");
    let file = safePath;
    try {
      if (!statSync(file).isFile()) file = path.join(distDir, "index.html");
    } catch {
      file = path.join(distDir, "index.html");
    }
    const body = readFileSync(file);
    res.writeHead(200, { "content-type": MIME[path.extname(file).toLowerCase()] ?? "application/octet-stream" });
    res.end(body);
  });
}

async function screenshot(page, name) {
  const target = path.join(outDir, name);
  await page.screenshot({ path: target });
  const size = statSync(target).size;
  if (size < 4096) throw new Error(`screenshot ${name} is suspiciously small (${size} bytes)`);
  const body = await page.locator("body").innerText();
  const homeLeak = /(?:[A-Za-z]:[\\/]+Users[\\/]+|\/home\/|\/Users\/)(?!user\b|runner\b|public\b|shared\b)[A-Za-z0-9_][A-Za-z0-9._-]*/i;
  if (/\bAMD\b|EPYC|Ryzen|Radeon/i.test(body) || homeLeak.test(body)) {
    throw new Error(`personal/local leak detected in ${name}`);
  }
  if (/\bv?1\.0\.5\b/.test(body)) {
    throw new Error(`stale v1.0.5 version badge detected in ${name}`);
  }
  return { name, bytes: size };
}

const server = startStaticServer();
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const baseURL = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
  await page.addInitScript(() => {
    localStorage.setItem("fcode-formal", "1");
    localStorage.setItem("fcode-onboarding-done", "1");
    localStorage.setItem("fcode-theme", "dark");
    localStorage.setItem("fcode-locale", "en");
    localStorage.setItem(
      "fcode-mock-settings",
      JSON.stringify({ theme: "dark", locale: "en", onboarding_completed: true, formal_mascot: false }),
    );
  });
  await page.addInitScript(mockDaemon);
  const results = [];
  const url = `${baseURL}/?scenario=visuals&session=${SESSION_ID}`;

  await page.goto(url, { waitUntil: "networkidle" });
  await page.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await page.locator(".tool-group").first().waitFor({ state: "visible", timeout: 15_000 });
  await page.waitForTimeout(800);
  results.push(await screenshot(page, "desktop-dark.png"));

  await page.click("#theme-toggle");
  await page.waitForFunction(() => document.body.classList.contains("light"), null, { timeout: 5000 });
  await page.waitForTimeout(500);
  results.push(await screenshot(page, "desktop-light.png"));

  await page.evaluate(() => localStorage.setItem("fcode-theme", "dark"));
  await page.reload({ waitUntil: "networkidle" });
  await page.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await page.waitForTimeout(600);
  await page.click("#side-tabs [data-tab='schedules']");
  await page.locator("[data-shell-view='automations']").waitFor({ state: "visible" });
  await page.locator(".automation-card").first().waitFor({ state: "visible", timeout: 10_000 });
  results.push(await screenshot(page, "desktop-automations.png"));

  await page.click("#side-tabs [data-tab='mcp']");
  await page.locator("[data-shell-view='mcp']").waitFor({ state: "visible" });
  await page.waitForTimeout(400);
  results.push(await screenshot(page, "desktop-mcp.png"));

  await page.click("#side-tabs [data-tab='settings']");
  await page.locator("[data-shell-view='settings']").waitFor({ state: "visible" });
  await page.waitForTimeout(400);
  results.push(await screenshot(page, "desktop-settings.png"));

  await page.goto(url, { waitUntil: "networkidle" });
  await page.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await page.waitForTimeout(1600);
  await page.click("#inspector-toggle");
  await page.waitForFunction(() => document.querySelector("#app")?.classList.contains("inspector-open"), null, { timeout: 5000 });
  await page.waitForTimeout(500);
  results.push(await screenshot(page, "desktop-swarm.png"));

  // v1.0.6 vertical pack: declarative panels in topbar, sidebar, workbench,
  // and the inspector tab, all rendered from the neutral acme-release fixture.
  await page.goto(url, { waitUntil: "networkidle" });
  await page.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await page.locator("#vertical-badge").waitFor({ state: "visible", timeout: 15_000 });
  await page.waitForFunction(() => document.querySelector("#vertical-badge")?.textContent?.includes("ACME Release"), null, { timeout: 10_000 });
  await page.locator("#vertical-sidebar [data-vertical-panel='acme_release_details']").waitFor({ state: "visible", timeout: 10_000 });
  await page.locator("#vertical-workbench [data-vertical-panel='acme_release_table'] .vertical-table tbody tr").first().waitFor({ state: "visible", timeout: 10_000 });
  await page.locator("#vertical-topbar-panels [data-vertical-panel='acme_release_badge']").waitFor({ state: "visible", timeout: 10_000 });
  await page.click("#inspector-toggle");
  await page.waitForFunction(() => document.querySelector("#app")?.classList.contains("inspector-open"), null, { timeout: 5000 });
  const verticalTab = page.locator("#inspector-tabs [data-vertical-inspector-tab]");
  await verticalTab.waitFor({ state: "visible", timeout: 10_000 });
  await verticalTab.click();
  await page.locator("#inspector-body [data-vertical-panel='acme_release_status'] .vertical-ledger-row").first().waitFor({ state: "visible", timeout: 10_000 });
  await page.waitForTimeout(500);
  results.push(await screenshot(page, "desktop-verticals.png"));

  // v1.0.6 session notes: Inspector Notes tab with real SQLite-backed shape.
  await page.locator("#inspector-tabs [data-panel='notes']").click();
  await page.locator("#inspector-body .note-item").first().waitFor({ state: "visible", timeout: 10_000 });
  await page.waitForFunction(() => document.querySelectorAll("#inspector-body .note-item").length >= 2, null, { timeout: 10_000 });
  await page.waitForTimeout(400);
  results.push(await screenshot(page, "desktop-notes.png"));

  process.stdout.write(`${JSON.stringify({ ok: true, outDir, screenshots: results }, null, 2)}\n`);
} finally {
  await browser.close();
  await new Promise((resolve) => server.close(resolve));
}
