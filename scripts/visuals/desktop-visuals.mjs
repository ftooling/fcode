// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Deterministic Desktop captures from the production bundle on a neutral
// `acme-api` fixture. Uses 2x device density for full windows and element
// crops, strips metadata, and writes WebP files into website/public/demo by
// default. Designed for GitHub Actions runners (zero personal paths or local
// host data); outputs are uploaded by `.github/workflows/visuals.yml`.

import { createServer } from "node:http";
import { createRequire } from "node:module";
import { mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { mockDaemon } from "../../apps/desktop/e2e/mock-daemon.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const distDir = path.join(root, "apps/desktop/dist");
const outDir = path.resolve(process.argv[2] ?? path.join(root, "website/public/demo"));
mkdirSync(outDir, { recursive: true });
const desktopRequire = createRequire(path.join(root, "apps/desktop/package.json"));
const websiteRequire = createRequire(path.join(root, "website/package.json"));
const { chromium } = desktopRequire("playwright");
const sharp = websiteRequire("sharp");

const SESSION_ID = "019b0000-0000-7000-8000-000000000001";
const FULL_WIDTH = 1680;
const FULL_HEIGHT = 1050;
const MAX_BYTES = 120 * 1024;
const EXPECTED = {
  "fcode-desktop-session-dark.webp": [1680, 1050],
  "fcode-desktop-session-light.webp": [1680, 1050],
  "fcode-desktop-automations-dark.webp": [1680, 1050],
  "fcode-desktop-mcp-dark.webp": [1680, 1050],
  "fcode-desktop-swarm-dark.webp": [1680, 1050],
  "fcode-desktop-verticals-dark.webp": [1680, 1050],
  "fcode-desktop-notes-dark.webp": [1680, 1050],
  "fcode-desktop-transcript-dark.webp": [1376, 330],
  "fcode-desktop-transcript-light.webp": [1376, 330],
  "fcode-desktop-mission-panel-dark.webp": [742, 1068],
  "fcode-desktop-diff-panel-dark.webp": [742, 530],
  "fcode-desktop-notes-panel-dark.webp": [686, 510],
  "fcode-desktop-verticals-status-dark.webp": [686, 350],
};
const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".webp": "image/webp",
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

async function assertCleanPage(page, label) {
  const body = await page.locator("body").innerText();
  const homeLeak = /(?:[A-Za-z]:[\\/]+Users[\\/]+|\/home\/|\/Users\/)(?!user\b|runner\b|public\b|shared\b)[A-Za-z0-9_][A-Za-z0-9._-]*/i;
  if (/\bAMD\b|EPYC|Ryzen|Radeon/i.test(body) || homeLeak.test(body)) {
    throw new Error(`personal/local leak detected in ${label}`);
  }
  if (/\bv?1\.0\.5\b/.test(body)) {
    throw new Error(`stale v1.0.5 version badge detected in ${label}`);
  }
}

async function writeWebp(png, name, { resize = false } = {}) {
  const target = path.join(outDir, name);
  let pipeline = sharp(png);
  if (resize) {
    pipeline = pipeline.resize(FULL_WIDTH, FULL_HEIGHT, { fit: "fill" });
  }
  const buffer = await pipeline.webp({ quality: 88, effort: 6, smartSubsample: true }).toBuffer();
  writeFileSync(target, buffer);
  const size = statSync(target).size;
  if (size < 4096) throw new Error(`picture ${name} is suspiciously small (${size} bytes)`);
  if (size > MAX_BYTES) throw new Error(`picture ${name} exceeds ${MAX_BYTES} bytes (${size})`);
  const meta = await sharp(buffer).metadata();
  if (meta.format !== "webp") throw new Error(`picture ${name} is not WebP`);
  if (meta.exif || meta.xmp || meta.icc) throw new Error(`picture ${name} kept embedded metadata`);
  const expected = EXPECTED[name];
  if (!expected) throw new Error(`picture ${name} has no expected dimensions`);
  if (meta.width !== expected[0] || meta.height !== expected[1]) {
    throw new Error(`picture ${name} is ${meta.width}x${meta.height}, expected ${expected[0]}x${expected[1]}`);
  }
  return { name, bytes: size, width: meta.width, height: meta.height };
}

async function stagePage(browser, viewport = { width: 1440, height: 900 }) {
  const page = await browser.newPage({ viewport, deviceScaleFactor: 2 });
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
  return page;
}

// Union of the direct visible children of a root element, expanded vertically
// to include the root's bottom padding. Used for inspector panels whose
// element box extends to the viewport bottom: the capture stops at the last
// rendered control instead of saving empty space.
async function panelContentClip(page, selector) {
  return page.evaluate((sel) => {
    const root = document.querySelector(sel);
    if (!root) throw new Error(`missing ${sel}`);
    const rootRect = root.getBoundingClientRect();
    let bottom = rootRect.top;
    for (const el of root.children) {
      const style = getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden") continue;
      const rect = el.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) continue;
      bottom = Math.max(bottom, rect.bottom);
    }
    if (bottom <= rootRect.top) throw new Error(`empty ${sel}`);
    const style = getComputedStyle(root);
    const bottomPad = Number.parseFloat(style.paddingBottom) || 0;
    const x = Math.round(rootRect.left);
    const y = Math.round(rootRect.top);
    const width = Math.round(rootRect.width);
    const height = Math.ceil(bottom + bottomPad) - y;
    return { x, y, width, height };
  }, selector);
}

async function boxClip(page, selector) {
  const box = await page.locator(selector).boundingBox();
  if (!box) throw new Error(`missing ${selector}`);
  const x = Math.floor(box.x);
  const y = Math.floor(box.y);
  return {
    x,
    y,
    width: Math.ceil(box.x + box.width) - x,
    height: Math.ceil(box.y + box.height) - y,
  };
}

async function transcriptClip(page) {
  return page.evaluate(() => {
    const messages = document.querySelectorAll(".message.assistant");
    const message = messages[messages.length - 1];
    const body = message?.querySelector(".message-body");
    if (!body) throw new Error("missing last assistant message body");
    const blocks = [];
    for (const el of body.children) {
      const style = getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden") continue;
      if (el.matches("details.reasoning")) continue;
      const rect = el.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) continue;
      blocks.push(el);
      if (el.matches(".md-table-wrap")) break;
    }
    if (!blocks.some((el) => el.matches(".md-table-wrap"))) {
      throw new Error("last assistant message has no plan table");
    }
    let left = Infinity;
    let top = Infinity;
    let right = -Infinity;
    let bottom = -Infinity;
    for (const el of blocks) {
      const rect = el.getBoundingClientRect();
      left = Math.min(left, rect.left);
      top = Math.min(top, rect.top);
      right = Math.max(right, rect.right);
      bottom = Math.max(bottom, rect.bottom);
    }
    const x = Math.round(left);
    const y = Math.floor(top);
    return {
      x,
      y,
      width: Math.ceil(right) - x,
      height: Math.ceil(bottom) - y,
    };
  });
}

const server = startStaticServer();
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const baseURL = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ headless: true });
try {
  const results = [];
  const url = `${baseURL}/?scenario=visuals&session=${SESSION_ID}`;

  // Full-window captures at 1440x900 and 2x density (2880x1800 source),
  // published at 1680x1050.
  const page = await stagePage(browser);
  await page.goto(url, { waitUntil: "networkidle" });
  await page.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await page.locator(".tool-group").first().waitFor({ state: "visible", timeout: 15_000 });
  await page.waitForTimeout(800);
  await assertCleanPage(page, "session dark");
  results.push(await writeWebp(await page.screenshot({ type: "png" }), "fcode-desktop-session-dark.webp", { resize: true }));

  await page.click("#theme-toggle");
  await page.waitForFunction(() => document.body.classList.contains("light"), null, { timeout: 5000 });
  await page.waitForTimeout(500);
  await assertCleanPage(page, "session light");
  results.push(await writeWebp(await page.screenshot({ type: "png" }), "fcode-desktop-session-light.webp", { resize: true }));

  await page.evaluate(() => localStorage.setItem("fcode-theme", "dark"));
  await page.reload({ waitUntil: "networkidle" });
  await page.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await page.waitForTimeout(600);
  await page.click("#side-tabs [data-tab='schedules']");
  await page.locator("[data-shell-view='automations']").waitFor({ state: "visible" });
  await page.locator(".automation-card").first().waitFor({ state: "visible", timeout: 10_000 });
  await page.waitForTimeout(400);
  results.push(
    await writeWebp(await page.screenshot({ type: "png" }), "fcode-desktop-automations-dark.webp", { resize: true }),
  );

  await page.click("#side-tabs [data-tab='mcp']");
  await page.locator("[data-shell-view='mcp']").waitFor({ state: "visible" });
  await page.waitForTimeout(400);
  results.push(await writeWebp(await page.screenshot({ type: "png" }), "fcode-desktop-mcp-dark.webp", { resize: true }));

  await page.goto(url, { waitUntil: "networkidle" });
  await page.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await page.waitForTimeout(1600);
  await page.click("#inspector-toggle");
  await page.waitForFunction(() => document.querySelector("#app")?.classList.contains("inspector-open"), null, { timeout: 5000 });
  await page.locator("#inspector-body .mission-graph").waitFor({ state: "visible", timeout: 10_000 });
  await page.waitForTimeout(500);
  await assertCleanPage(page, "swarm");
  results.push(await writeWebp(await page.screenshot({ type: "png" }), "fcode-desktop-swarm-dark.webp", { resize: true }));
  const missionClip = await panelContentClip(page, "#inspector-body");
  results.push(
    await writeWebp(
      await page.screenshot({ type: "png", clip: missionClip }),
      "fcode-desktop-mission-panel-dark.webp",
    ),
  );

  await page.locator("#inspector-tabs [data-panel='diff']").click();
  await page.locator("#inspector-body .diff-view").waitFor({ state: "visible", timeout: 10_000 });
  await page.waitForTimeout(400);
  const diffClip = await panelContentClip(page, "#inspector-body");
  results.push(
    await writeWebp(
      await page.screenshot({ type: "png", clip: diffClip }),
      "fcode-desktop-diff-panel-dark.webp",
    ),
  );

  await page.locator("#inspector-tabs [data-panel='notes']").click();
  await page.locator("#inspector-body .note-list").waitFor({ state: "visible", timeout: 10_000 });
  await page.waitForFunction(() => document.querySelectorAll("#inspector-body .note-item").length >= 2, null, { timeout: 10_000 });
  await page.waitForTimeout(400);
  const notesClip = await boxClip(page, "#inspector-body .note-list");
  results.push(
    await writeWebp(
      await page.screenshot({ type: "png", clip: notesClip }),
      "fcode-desktop-notes-panel-dark.webp",
    ),
  );
  results.push(await writeWebp(await page.screenshot({ type: "png" }), "fcode-desktop-notes-dark.webp", { resize: true }));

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
  await assertCleanPage(page, "verticals");
  results.push(await writeWebp(await page.screenshot({ type: "png" }), "fcode-desktop-verticals-dark.webp", { resize: true }));
  const verticalsClip = await boxClip(page, "#inspector-body .vertical-panel");
  results.push(
    await writeWebp(
      await page.screenshot({ type: "png", clip: verticalsClip }),
      "fcode-desktop-verticals-status-dark.webp",
    ),
  );

  // Compact session transcript crop at a 1024px viewport: the message column
  // is 687 CSS px, so showing it at 687 px keeps body text at 12.5 px and table
  // text at 11.5 px. Same screen in dark and light themes for README.
  const compact = await stagePage(browser, { width: 1024, height: 900 });
  await compact.goto(url, { waitUntil: "networkidle" });
  await compact.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await compact.locator(".tool-group").first().waitFor({ state: "visible", timeout: 15_000 });
  await compact.waitForTimeout(800);
  await assertCleanPage(compact, "transcript dark");
  const transcriptDarkClip = await transcriptClip(compact);
  results.push(
    await writeWebp(
      await compact.screenshot({ type: "png", clip: transcriptDarkClip }),
      "fcode-desktop-transcript-dark.webp",
    ),
  );
  await compact.click("#theme-toggle");
  await compact.waitForFunction(() => document.body.classList.contains("light"), null, { timeout: 5000 });
  await compact.waitForTimeout(500);
  await assertCleanPage(compact, "transcript light");
  const transcriptLightClip = await transcriptClip(compact);
  results.push(
    await writeWebp(
      await compact.screenshot({ type: "png", clip: transcriptLightClip }),
      "fcode-desktop-transcript-light.webp",
    ),
  );
  await compact.close();

  process.stdout.write(`${JSON.stringify({ ok: true, outDir, pictures: results }, null, 2)}\n`);
} finally {
  await browser.close();
  await new Promise((resolve) => server.close(resolve));
}
