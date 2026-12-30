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
const cargoToml = readFileSync(path.join(root, "Cargo.toml"), "utf8");
const releaseVersion = /\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m.exec(cargoToml)?.[1];
if (!releaseVersion) throw new Error("missing [workspace.package] version in Cargo.toml");
const outDir = path.resolve(process.argv[2] ?? path.join(root, "website/public/demo"));
mkdirSync(outDir, { recursive: true });
const desktopRequire = createRequire(path.join(root, "apps/desktop/package.json"));
const websiteRequire = createRequire(path.join(root, "website/package.json"));
const { chromium } = desktopRequire("playwright");
const sharp = websiteRequire("sharp");

const SESSION_ID = "019b0000-0000-7000-8000-000000000001";
const MAX_BYTES = 100 * 1024;
const EXPECTED = {
  "fcode-desktop-session-dark.webp": [1680, 1050],
  "fcode-desktop-session-light.webp": [1680, 1050],
  "fcode-desktop-mission-panel-dark.webp": [742, 1068],
  "fcode-desktop-diff-panel-dark.webp": [742, 530],
  "fcode-desktop-notes-panel-dark.webp": [686, 510],
  "fcode-desktop-verticals-status-dark.webp": [686, 350],
  "fcode-desktop-layout-dark.webp": [2360, 1520],
  "fcode-desktop-settings-providers-dark.webp": [846, 2048],
  "fcode-desktop-provider-wizard-dark.webp": [1692, 1824],
  "fcode-desktop-context-menu-dark.webp": [480, 664],
  "fcode-desktop-approval-dark.webp": [860, 516],
  "fcode-desktop-terminal-dark.webp": [760, 500],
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
  if (/\bv?1\.0\.(?:5|6)\b/.test(body)) {
    throw new Error(`stale version badge detected in ${label}`);
  }
}

async function assertCleanSession(page, label, version) {
  const body = await page.locator("body").innerText();
  for (const forbidden of ["ACME Release", "Checks Matrix", "Release Details", "Release Gate"]) {
    if (body.includes(forbidden)) throw new Error(`${label} still shows vertical fixture: ${forbidden}`);
  }
  if (!body.includes("demo/local-model")) throw new Error(`${label} is missing demo/local-model`);
  if (!body.includes(`v${version}`)) throw new Error(`${label} is missing v${version}`);
  if (!body.includes("Retry-After")) throw new Error(`${label} is missing the edit diff`);
  const layout = await page.evaluate(() => {
    const chat = document.querySelector("#chat");
    const messages = [...document.querySelectorAll("#chat .message")];
    if (!chat || messages.length === 0) throw new Error("missing chat messages");
    const chatRect = chat.getBoundingClientRect();
    const lastRect = messages.at(-1).getBoundingClientRect();
    const sidebarFooter = document.querySelector(".sidebar-footer")?.getBoundingClientRect();
    const edit = [...document.querySelectorAll(".tool-card")].find((card) => card.textContent?.includes("edit_file"));
    return {
      chatScrollHeight: chat.scrollHeight,
      chatClientHeight: chat.clientHeight,
      chatTop: chatRect.top,
      chatBottom: chatRect.bottom,
      firstTop: messages[0].getBoundingClientRect().top,
      lastBottom: lastRect.bottom,
      editOpen: Boolean(edit?.open),
      sidebarFooterBottom: sidebarFooter?.bottom ?? null,
      viewportHeight: innerHeight,
    };
  });
  if (layout.chatScrollHeight > layout.chatClientHeight + 1) {
    throw new Error(`${label} conversation scrolls (${layout.chatScrollHeight} > ${layout.chatClientHeight})`);
  }
  if (layout.firstTop < layout.chatTop - 1 || layout.lastBottom > layout.chatBottom + 1) {
    throw new Error(`${label} conversation is clipped by the chat viewport`);
  }
  if (!layout.editOpen) throw new Error(`${label} edit diff card is not open`);
  if (layout.sidebarFooterBottom === null || layout.sidebarFooterBottom > layout.viewportHeight + 1) {
    throw new Error(`${label} sidebar footer is clipped`);
  }
}

async function writeWebp(png, name, quality = 88) {
  const target = path.join(outDir, name);
  const buffer = await sharp(png).webp({ quality, effort: 6, smartSubsample: true }).toBuffer();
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

function padClip(clip, pad) {
  return {
    x: clip.x - pad,
    y: clip.y - pad,
    width: clip.width + pad * 2,
    height: clip.height + pad * 2,
  };
}

const server = startStaticServer();
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const baseURL = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ headless: true });
try {
  const results = [];
  const versionQuery = `version=${encodeURIComponent(releaseVersion)}`;
  const cleanUrl = `${baseURL}/?scenario=visuals-clean&session=${SESSION_ID}&${versionQuery}`;
  const url = `${baseURL}/?scenario=visuals&session=${SESSION_ID}&${versionQuery}`;

  // Session window at 840x525 and 2x density (1680x1050 output). Clean
  // scenario: no vertical pack, demo/local-model, Cargo.toml version, and a
  // short request -> read + edit diff -> passing-tests conversation that fits
  // fully in the viewport without clipping.
  const sessionPage = await stagePage(browser, { width: 840, height: 525 });
  await sessionPage.goto(cleanUrl, { waitUntil: "networkidle" });
  await sessionPage.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await sessionPage.locator(".tool-card").first().waitFor({ state: "visible", timeout: 15_000 });
  const editCard = sessionPage.locator(".tool-card").filter({ hasText: "edit_file" });
  await editCard.locator("summary").click();
  await editCard.locator(".tool-output").waitFor({ state: "visible", timeout: 5000 });
  await sessionPage.waitForTimeout(700);
  await assertCleanPage(sessionPage, "session dark");
  await assertCleanSession(sessionPage, "session dark", releaseVersion);
  results.push(await writeWebp(await sessionPage.screenshot({ type: "png" }), "fcode-desktop-session-dark.webp"));

  await sessionPage.click("#theme-toggle");
  await sessionPage.waitForFunction(() => document.body.classList.contains("light"), null, { timeout: 5000 });
  await sessionPage.locator("#toast").waitFor({ state: "hidden", timeout: 8000 });
  await sessionPage.waitForTimeout(300);
  await assertCleanPage(sessionPage, "session light");
  await assertCleanSession(sessionPage, "session light", releaseVersion);
  results.push(await writeWebp(await sessionPage.screenshot({ type: "png" }), "fcode-desktop-session-light.webp"));
  await sessionPage.close();

  // Inspector panel captures at 1440x900 and 2x density.
  const page = await stagePage(browser);
  await page.goto(url, { waitUntil: "networkidle" });
  await page.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await page.waitForTimeout(1600);
  await page.click("#inspector-toggle");
  await page.waitForFunction(() => document.querySelector("#app")?.classList.contains("inspector-open"), null, { timeout: 5000 });
  await page.locator("#inspector-body .mission-graph").waitFor({ state: "visible", timeout: 10_000 });
  await page.waitForTimeout(500);
  await assertCleanPage(page, "swarm");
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

  // Vertical pack: declarative panels in topbar, sidebar, workbench,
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
  const verticalsClip = await boxClip(page, "#inspector-body .vertical-panel");
  results.push(
    await writeWebp(
      await page.screenshot({ type: "png", clip: verticalsClip }),
      "fcode-desktop-verticals-status-dark.webp",
    ),
  );

  // Docs pictures for the Desktop, Providers, and Bridge pages. Same clean
  // fixture and 2x density; detail shots are cropped so they stay readable on
  // phones instead of shrinking the whole window.

  // Whole-app layout with terminal drawer and diff inspector open. Numbered
  // markers 1-5 match the Layout list on desktop.md; the scrim is hidden only
  // for this overview so every region stays legible.
  const layoutPage = await stagePage(browser, { width: 1180, height: 760 });
  await layoutPage.goto(cleanUrl, { waitUntil: "networkidle" });
  await layoutPage.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await layoutPage.locator(".tool-card").first().waitFor({ state: "visible", timeout: 15_000 });
  await layoutPage.click("#terminal-button");
  await layoutPage.waitForFunction(() => document.querySelector("#app")?.classList.contains("terminal-open"), null, { timeout: 5000 });
  await layoutPage.evaluate(() => document.querySelector("#inspector-toggle")?.click());
  await layoutPage.waitForFunction(() => document.querySelector("#app")?.classList.contains("inspector-open"), null, { timeout: 5000 });
  await layoutPage.locator("#inspector-tabs [data-panel='diff']").click();
  await layoutPage.locator("#inspector-body .diff-view").waitFor({ state: "visible", timeout: 10_000 });
  await layoutPage.evaluate(() => {
    const scrim = document.querySelector("#inspector-scrim");
    if (scrim) scrim.hidden = true;
  });
  await layoutPage.locator("#terminal-tab-log").click();
  await layoutPage.locator("#daemon-log").waitFor({ state: "visible", timeout: 5000 });
  await layoutPage.waitForTimeout(600);
  await assertCleanPage(layoutPage, "layout");
  await layoutPage.evaluate(() => {
    const markers = [
      ["1", "#sidebar", 172, 8],
      ["2", ".topbar", 452, 14],
      ["3", ".composer-wrap", 532, 10],
      ["4", "#inspector", 316, 10],
      ["5", "#terminal-drawer", 502, 8],
    ];
    const layer = document.createElement("div");
    layer.id = "fcode-shot-markers";
    layer.style.cssText = "position:fixed;inset:0;z-index:99999;pointer-events:none";
    for (const [label, selector, dx, dy] of markers) {
      const target = document.querySelector(selector);
      if (!target) continue;
      const rect = target.getBoundingClientRect();
      const marker = document.createElement("div");
      marker.textContent = label;
      marker.style.cssText = `position:fixed;left:${rect.left + dx}px;top:${rect.top + dy}px;width:56px;height:56px;border-radius:99px;background:#E5484D;color:#FFFFFF;font:700 30px/56px Archivo,sans-serif;text-align:center;box-shadow:0 0 0 3px #090D12,0 4px 16px rgba(0,0,0,0.45)`;
      layer.appendChild(marker);
    }
    document.body.appendChild(layer);
  });
  await layoutPage.waitForTimeout(150);
  results.push(await writeWebp(await layoutPage.screenshot({ type: "png" }), "fcode-desktop-layout-dark.webp", 72));
  await layoutPage.evaluate(() => document.querySelector("#fcode-shot-markers")?.remove());
  await layoutPage.close();

  // Settings hub Providers pane, cropped to the full provider list column.
  const settingsPage = await stagePage(browser, { width: 900, height: 1200 });
  await settingsPage.goto(cleanUrl, { waitUntil: "networkidle" });
  await settingsPage.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await settingsPage.click("#side-tabs [data-tab='settings']");
  await settingsPage.locator("[data-shell-view='settings'] .settings-hub-nav [data-settings='providers']").click();
  await settingsPage.locator("[data-shell-view='settings'] .provider-list").waitFor({ state: "visible", timeout: 10_000 });
  await settingsPage.waitForTimeout(400);
  await assertCleanPage(settingsPage, "settings providers");
  const settingsPane = settingsPage.locator("[data-shell-view='settings'] .settings-hub-pane");
  const paneOverflow = await settingsPane.evaluate((pane) => pane.scrollWidth - pane.clientWidth);
  if (paneOverflow > 1) throw new Error(`settings providers pane overflows horizontally by ${paneOverflow}px`);
  const settingsClip = padClip(await boxClip(settingsPage, "[data-shell-view='settings'] .settings-hub-pane"), 16);
  results.push(
    await writeWebp(
      await settingsPage.screenshot({ type: "png", clip: settingsClip }),
      "fcode-desktop-settings-providers-dark.webp",
      80,
    ),
  );
  await settingsPage.close();

  // Two-step provider wizard catalog, as opened from Settings. The taller
  // viewport keeps the whole modal visible, and the clip includes every edge.
  const wizardPage = await stagePage(browser, { width: 900, height: 1100 });
  await wizardPage.goto(cleanUrl, { waitUntil: "networkidle" });
  await wizardPage.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await wizardPage.click("#side-tabs [data-tab='settings']");
  await wizardPage.locator("[data-shell-view='settings'] .settings-hub-nav [data-settings='providers']").click();
  await wizardPage.locator("[data-shell-view='settings'] [data-action='open-provider-wizard']").first().click();
  await wizardPage.locator("#modal-card .provider-wizard").waitFor({ state: "visible", timeout: 10_000 });
  await wizardPage.waitForTimeout(400);
  await assertCleanPage(wizardPage, "provider wizard");
  const wizardOverflow = await wizardPage.locator("#modal-card").evaluate((modal) => modal.scrollHeight - modal.clientHeight);
  if (wizardOverflow > 1) throw new Error(`provider wizard modal scrolls vertically by ${wizardOverflow}px`);
  const wizardClip = await boxClip(wizardPage, "#modal-card");
  results.push(
    await writeWebp(
      await wizardPage.screenshot({ type: "png", clip: wizardClip }),
      "fcode-desktop-provider-wizard-dark.webp",
      80,
    ),
  );
  await wizardPage.close();

  // Project context menu on the clean sidebar. Open it near the start of the
  // project row so the menu stays inside the sidebar, then crop to the sidebar
  // with a narrow strip of empty workspace background. No chat text is cut.
  const menuPage = await stagePage(browser, { width: 1120, height: 720 });
  await menuPage.goto(cleanUrl, { waitUntil: "networkidle" });
  await menuPage.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  const projectRow = menuPage.locator("#project-tree [data-tree-project]").first();
  const projectBox = await projectRow.boundingBox();
  if (!projectBox) throw new Error("missing project row");
  await menuPage.mouse.click(projectBox.x + 2, projectBox.y + 10, { button: "right" });
  await menuPage.locator("#fcode-context-menu").waitFor({ state: "visible", timeout: 5000 });
  await menuPage.waitForTimeout(300);
  const menuBox = await menuPage.locator("#fcode-context-menu").boundingBox();
  const menuClip = { x: 0, y: 384, width: 240, height: 332 };
  if (
    !menuBox
    || menuBox.x < menuClip.x
    || menuBox.y < menuClip.y
    || menuBox.x + menuBox.width > menuClip.x + menuClip.width - 8
    || menuBox.y + menuBox.height > menuClip.y + menuClip.height - 8
  ) {
    throw new Error("context menu falls outside its crop");
  }
  await assertCleanPage(menuPage, "context menu");
  results.push(
    await writeWebp(
      await menuPage.screenshot({ type: "png", clip: menuClip }),
      "fcode-desktop-context-menu-dark.webp",
      82,
    ),
  );
  await menuPage.close();

  // Approval card in ask mode with Inspect args open.
  const approvalPage = await stagePage(browser, { width: 1000, height: 700 });
  await approvalPage.goto(`${baseURL}/?scenario=approval&session=${SESSION_ID}&${versionQuery}`, { waitUntil: "networkidle" });
  await approvalPage.locator(".approval-card").waitFor({ state: "visible", timeout: 15_000 });
  await approvalPage.locator("[data-approval-inspect]").click();
  await approvalPage.locator(".approval-args").waitFor({ state: "visible", timeout: 5000 });
  await approvalPage.waitForTimeout(300);
  await assertCleanPage(approvalPage, "approval");
  const approvalClip = padClip(await boxClip(approvalPage, ".approval-card"), 14);
  results.push(
    await writeWebp(
      await approvalPage.screenshot({ type: "png", clip: approvalClip }),
      "fcode-desktop-approval-dark.webp",
      82,
    ),
  );
  await approvalPage.close();

  // Terminal drawer with the daemon log tab active.
  const terminalPage = await stagePage(browser, { width: 1120, height: 720 });
  await terminalPage.goto(cleanUrl, { waitUntil: "networkidle" });
  await terminalPage.locator(".message.assistant").last().waitFor({ state: "visible", timeout: 15_000 });
  await terminalPage.click("#terminal-button");
  await terminalPage.waitForFunction(() => document.querySelector("#app")?.classList.contains("terminal-open"), null, { timeout: 5000 });
  await terminalPage.locator("#terminal-tab-log").click();
  await terminalPage.locator("#daemon-log").waitFor({ state: "visible", timeout: 5000 });
  const daemonLog = await terminalPage.locator("#daemon-log").innerText();
  if (!daemonLog.includes("daemon starting profile=stable")) {
    throw new Error("daemon log fixture did not render");
  }
  await terminalPage.waitForTimeout(400);
  await assertCleanPage(terminalPage, "terminal");
  results.push(
    await writeWebp(
      await terminalPage.screenshot({ type: "png", clip: { x: 228, y: 470, width: 380, height: 250 } }),
      "fcode-desktop-terminal-dark.webp",
      80,
    ),
  );
  await terminalPage.close();

  process.stdout.write(`${JSON.stringify({ ok: true, outDir, pictures: results }, null, 2)}\n`);
} finally {
  await browser.close();
  await new Promise((resolve) => server.close(resolve));
}
