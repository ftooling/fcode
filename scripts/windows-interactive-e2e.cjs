// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Live Windows WebView2 + real daemon interactive E2E for v1.0.4.
// Verifies: WSL environment switch + remote browser + run_command ls in WSL,
// composer image paste/lightbox + chat bubble image preview, queue Send now
// (steer), tool group persistence, scroll anchoring, and no fake model switch.

const { chromium } = require("playwright-core");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");

const PNG_DATA_URL =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8/5+hHgAHggJ/PchI7wAAAABJRU5ErkJggg==";
const distro = process.env.FCODE_E2E_WSL_DISTRO || "";
const wslPath = process.env.FCODE_E2E_WSL_PATH || "";
const shot = process.env.FCODE_E2E_SHOT || "C:/fcode-runtime/screenshots/desktop-v1.0.4-live.png";

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function waitUntil(fn, label, timeoutMs = 20_000) {
  const deadline = Date.now() + timeoutMs;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const value = await fn();
      if (value) return value;
    } catch (error) {
      lastError = error;
    }
    await sleep(150);
  }
  throw new Error(`timeout waiting for ${label}${lastError ? `: ${lastError}` : ""}`);
}

function normalizeWindowsPath(value) {
  return String(value ?? "")
    .trim()
    .replace(/\//g, "\\")
    .replace(/\\+$/, "")
    .toLowerCase();
}

function ensureLocalFixture(dir) {
  fs.mkdirSync(path.join(dir, "src"), { recursive: true });
  const writeIfMissing = (relative, content) => {
    const target = path.join(dir, relative);
    if (!fs.existsSync(target)) fs.writeFileSync(target, content);
  };
  writeIfMissing(
    "Cargo.toml",
    "[package]\nname = \"e2e-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
  );
  writeIfMissing(path.join("src", "lib.rs"), "pub fn ok() -> bool { true }\n");
  fs.writeFileSync(path.join(dir, "target.txt"), "baseline line\n");
  if (!fs.existsSync(path.join(dir, ".git"))) {
    execFileSync("git", ["init", "-q"], { cwd: dir });
  }
  execFileSync("git", ["-C", dir, "config", "user.name", "E2E Fixture"]);
  execFileSync("git", ["-C", dir, "config", "user.email", "fixture@example.invalid"]);
  execFileSync("git", ["-C", dir, "add", "-A"]);
  try {
    execFileSync(
      "git",
      ["-C", dir, "-c", "commit.gpgsign=false", "commit", "-q", "-m", "e2e fixture"],
      { stdio: "ignore" },
    );
  } catch {
    // Fixture already committed with the desired baseline.
  }
  const dirty = execFileSync("git", ["-C", dir, "status", "--porcelain", "--", "target.txt"]).toString();
  if (dirty.trim()) {
    throw new Error(`local E2E fixture target.txt is not committed: ${dirty}`);
  }
}

async function ensureFixtureWorkspace(page, fixtureDir) {
  const resolvedFixture = path.resolve(fixtureDir);
  ensureLocalFixture(resolvedFixture);
  const canonicalFixture = fs.realpathSync(resolvedFixture);
  const readWorkspace = () =>
    page.evaluate(() => document.querySelector("#workspace-path")?.textContent?.trim() ?? "");
  const current = await readWorkspace();
  if (normalizeWindowsPath(current) === normalizeWindowsPath(canonicalFixture)) return;
  const switched = await page.evaluate(async (target) => {
    const internals = window.__TAURI_INTERNALS__;
    if (!internals || typeof internals.invoke !== "function") return false;
    await internals.invoke("set_workspace", { path: target });
    return true;
  }, canonicalFixture);
  if (!switched) {
    throw new Error(`cannot select local E2E fixture workspace: ${canonicalFixture}`);
  }
  await page.reload({ waitUntil: "domcontentloaded" });
  await page.waitForTimeout(3500);
  await waitUntil(() => page.locator("#prompt").count(), "composer after fixture workspace switch");
  const onboardingSkip = page.locator("[data-onboarding-skip]");
  if (await onboardingSkip.isVisible().catch(() => false)) {
    await onboardingSkip.click();
    await page.waitForTimeout(300);
  }
  const selected = await readWorkspace();
  if (normalizeWindowsPath(selected) !== normalizeWindowsPath(canonicalFixture)) {
    throw new Error(`fixture workspace not selected: expected ${canonicalFixture}, got ${selected}`);
  }
}

(async () => {
  if (!distro || !wslPath) {
    throw new Error("FCODE_E2E_WSL_DISTRO and FCODE_E2E_WSL_PATH are required");
  }
  const cdpUrl = process.env.FCODE_E2E_CDP_URL || `http://127.0.0.1:${process.env.FCODE_E2E_CDP_PORT || 9222}`;
  const browser = await chromium.connectOverCDP(cdpUrl);
  const context = browser.contexts()[0];
  const pages = context.pages();
  const page = pages.find((candidate) => {
    const url = candidate.url();
    return url.includes("tauri.localhost") || url.startsWith("http://localhost") || url.startsWith("http://127.0.0.1");
  }) ?? pages[0];
  const errors = [];
  const unexpectedResponses = [];
  page.on("response", (response) => {
    const status = response.status();
    if (status === 409 || status >= 500) {
      unexpectedResponses.push(`${status} ${response.request().method()} ${response.url()}`);
    }
  });
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("pageerror", (error) => errors.push(String(error)));

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.waitForTimeout(3500);
  await waitUntil(() => page.locator("#prompt").count(), "composer");
  const initialBody = await page.locator("body").innerText();
  if (initialBody.toLowerCase().includes("daemon offline")) {
    throw new Error("daemon offline in desktop app");
  }
  const onboardingSkip = page.locator("[data-onboarding-skip]");
  if (await onboardingSkip.isVisible().catch(() => false)) {
    await onboardingSkip.click();
    await page.waitForTimeout(300);
  }

  // 0a. Ensure the isolated local fixture workspace exists and is selected.
  const fixturePath = process.env.FCODE_E2E_LOCAL_FIXTURE || "C:/fcode-runtime/e2e-fixture";
  await ensureFixtureWorkspace(page, fixturePath);

  // 0. Brand wordmark reveal: formal fcode, playful f*ckcode, zero shift/typo.
  const wordmark = page.locator("#wordmark");
  await wordmark.waitFor({ state: "visible" });
  if ((await wordmark.locator(".wordmark-formal").innerText()).trim() !== "fcode") {
    throw new Error("wordmark formal face is not fcode");
  }
  if ((await wordmark.locator(".wordmark-playful").innerText()).trim() !== "f*ckcode") {
    throw new Error("wordmark playful face is not f*ckcode");
  }
  if ((await page.content()).includes("f*ccode")) {
    throw new Error("legacy f*ccode typo present in DOM");
  }
  const wmBefore = await wordmark.boundingBox();
  await wordmark.hover();
  await page.waitForTimeout(300);
  const playfulOpacity = await wordmark
    .locator(".wordmark-playful")
    .evaluate((element) => getComputedStyle(element).opacity);
  if (Number.parseFloat(playfulOpacity) < 0.9) {
    throw new Error(`wordmark hover did not reveal f*ckcode: opacity=${playfulOpacity}`);
  }
  const wmHover = await wordmark.boundingBox();
  if (Math.abs((wmHover?.width ?? 0) - (wmBefore?.width ?? 0)) > 0.5) {
    throw new Error(`wordmark hover shifted layout: ${wmBefore?.width} -> ${wmHover?.width}`);
  }
  await page.mouse.move(4, 4);
  await page.waitForTimeout(200);

  // 0b. Phase 4 deterministic triggers on the local workspace fixture.
  const prompt = page.locator("#prompt");
  const localWorkspace = await page.evaluate(() =>
    document.querySelector("#workspace-path")?.textContent?.trim() ?? "",
  );
  await page.locator("#permission-pill").click();
  await page.locator("#mode-menu [data-mode-option='swarm-auto']").click();
  await page.waitForFunction(() => document.querySelector("#permission-pill")?.textContent?.trim() === "swarm-auto", null, { timeout: 5000 });

  await prompt.fill("MULTI_REPO_TEST");
  await prompt.press("Enter");
  await waitUntil(async () => (await page.locator("#chat").innerText()).includes("MULTI_REPO_TEST_DONE"), "MULTI_REPO_TEST", 30_000);
  {
    const outputs = await page.locator(".tool-card .tool-output").allTextContents();
    if (outputs.some((text) => text.toLowerCase().includes("not a git repository"))) {
      throw new Error(`MULTI_REPO_TEST git failed: ${JSON.stringify(outputs.slice(-4))}`);
    }
    if (!outputs.some((text) => text.includes("status: passed") || text.includes("kind: cargo") || text.includes("kind: multi-repo"))) {
      throw new Error(`MULTI_REPO_TEST diagnostics missing: ${JSON.stringify(outputs.slice(-4))}`);
    }
    if (!outputs.some((text) => text.includes("exit=0"))) {
      throw new Error(`MULTI_REPO_TEST git status did not exit 0: ${JSON.stringify(outputs.slice(-4))}`);
    }
  }

  await prompt.fill("POLICY_DENY_TEST");
  await prompt.press("Enter");
  await waitUntil(async () => (await page.locator("#chat").innerText()).includes("POLICY_DENY_TEST_DONE"), "POLICY_DENY_TEST", 20_000);
  {
    const chat = await page.locator("#chat").innerText();
    if (chat.includes("model backend failed")) {
      throw new Error("POLICY_DENY_TEST rendered a backend failure prefix");
    }
    const cards = await page.locator(".tool-card").evaluateAll((nodes) =>
      nodes.map((card) => ({
        target: card.querySelector(".tool-target")?.textContent ?? "",
        output: card.querySelector(".tool-output")?.textContent ?? "",
      })),
    );
    const pythonDenied = cards.some(
      (card) => card.target.includes("python") && card.output.includes("tool policy denied"),
    );
    const resetDenied = cards.some(
      (card) => card.target.includes("git") && card.output.includes("tool policy denied"),
    );
    if (!pythonDenied || !resetDenied) {
      throw new Error(
        `POLICY_DENY_TEST missing structured policy denial for python/git reset: ${JSON.stringify(cards)}`,
      );
    }
  }

  const targetFile = path.join(localWorkspace, "target.txt");
  const baselineBytes = fs.readFileSync(targetFile);
  const baselineSha = crypto.createHash("sha256").update(baselineBytes).digest("hex");
  await prompt.fill("EDIT_UNDO_TEST");
  await prompt.press("Enter");
  await waitUntil(async () => (await page.locator("#chat").innerText()).includes("EDIT_UNDO_TEST_DONE"), "EDIT_UNDO_TEST", 20_000);
  if (fs.readFileSync(targetFile, "utf8") !== "edited line\n") {
    throw new Error("EDIT_UNDO_TEST did not apply the edit");
  }
  await prompt.fill("/undo");
  await page.click("#send");
  await waitUntil(() => {
    try {
      return fs.readFileSync(targetFile, "utf8") === "baseline line\n";
    } catch {
      return false;
    }
  }, "EDIT_UNDO_TEST undo restore", 15_000);
  const restoredSha = crypto.createHash("sha256").update(fs.readFileSync(targetFile)).digest("hex");
  if (restoredSha !== baselineSha) {
    throw new Error(`EDIT_UNDO_TEST byte mismatch: ${restoredSha} != ${baselineSha}`);
  }
  const porcelain = execFileSync("git", ["-C", localWorkspace, "status", "--porcelain", "--", "target.txt"]).toString();
  if (porcelain.trim()) {
    throw new Error(`EDIT_UNDO_TEST left target.txt dirty: ${porcelain}`);
  }

  await prompt.fill("/swarm SWARM_DEDUP_TEST");
  await page.click("#send");
  let swarmView = null;
  await waitUntil(async () => {
    const response = await fetch("http://127.0.0.1:8899/api/v1/swarms");
    if (!response.ok) return false;
    const body = await response.json();
    const run = (body.runs ?? [])[0];
    if (!run || run.status === "running") return false;
    const viewResponse = await fetch(`http://127.0.0.1:8899/api/v1/swarms/${run.id}`);
    if (!viewResponse.ok) return false;
    swarmView = await viewResponse.json();
    return true;
  }, "SWARM_DEDUP_TEST terminal state", 30_000);
  {
    const serialized = JSON.stringify(swarmView?.events ?? []);
    if (!serialized.includes("model backend failed:")) {
      throw new Error("SWARM_DEDUP_TEST missing expected worker backend error");
    }
    const visit = (value) => {
      if (typeof value === "string") {
        if ((value.match(/model backend failed:/g) ?? []).length > 1) {
          throw new Error(`SWARM_DEDUP_TEST doubled backend prefix: ${value}`);
        }
      } else if (Array.isArray(value)) {
        value.forEach(visit);
      } else if (value && typeof value === "object") {
        Object.values(value).forEach(visit);
      }
    };
    visit(swarmView?.events ?? []);
    const lockResponse = await fetch("http://127.0.0.1:8899/api/v1/workspace-locks");
    const locks = await lockResponse.json();
    if ((locks.locks ?? []).some((lock) => lock.locked === true)) {
      throw new Error("SWARM_DEDUP_TEST leaked a workspace lock");
    }
  }

  // 1. Switch to the WSL environment via the clickable sidebar badge, browse
  // to the neutral fixture folder, and open it as the workspace.
  await page.locator("#environment-pill-sidebar").click();
  await page.locator("#env-menu").waitFor({ state: "visible" });
  await page.locator(`#env-menu [data-picker-item="wsl:${distro}"]`).click();
  await page.locator("#modal #remote-browser").waitFor({ state: "visible", timeout: 15_000 });
  const pathInput = page.locator("#modal [data-rb-path-input]");
  await pathInput.fill(wslPath);
  await pathInput.press("Enter");
  await waitUntil(async () => {
    const value = await page.locator("#modal .remote-browser-path").innerText().catch(() => "");
    return value.includes(wslPath.replace(/^\//, "").split("/").pop() || wslPath);
  }, "remote browser path");
  await page.locator("#modal [data-rb-select]").click();
  await page.locator("#modal").waitFor({ state: "hidden", timeout: 10_000 });
  await waitUntil(async () => (await page.locator("#environment-deck").innerText()).includes(`WSL · ${distro}`), "WSL composer badge");
  await waitUntil(async () => (await page.locator("#environment").innerText()).includes(`WSL · ${distro}`), "WSL sidebar badge");
  await waitUntil(async () => (await page.locator("#workspace-path").innerText()).includes(`wsl://${distro}`), "clean wsl:// workspace path");
  await waitUntil(() => page.locator("#project-tree .env-badge", { hasText: "WSL" }).count(), "project env badge");

  // 1b. Native custom context menu on right-click (never WebView2 browser menu).
  const projectNode = page.locator("#project-tree [data-project-node]").first();
  await projectNode.click({ button: "right" });
  const contextMenu = page.locator("#fcode-context-menu");
  await contextMenu.waitFor({ state: "visible", timeout: 5000 });
  const menuText = await contextMenu.innerText();
  for (const label of [
    "New session",
    "Open folder in file manager",
    "Open terminal here",
    "Copy project path",
    "Switch environment",
    "Inspect git repos",
    "Refresh project",
    "Remove from workspace list",
  ]) {
    if (!menuText.includes(label)) throw new Error(`project context menu missing: ${label}`);
  }
  const menuBox = await contextMenu.boundingBox();
  const viewport = page.viewportSize();
  if (!menuBox || menuBox.x < 8 || menuBox.y < 8 || menuBox.x + menuBox.width > viewport.width - 8 + 1 || menuBox.y + menuBox.height > viewport.height - 8 + 1) {
    throw new Error(`context menu escaped viewport padding: ${JSON.stringify(menuBox)}`);
  }
  await page.keyboard.press("Escape");
  await contextMenu.waitFor({ state: "hidden", timeout: 5000 });

  // 2. Shell-capable mode; switching modes must never produce fake model notes.
  await page.locator("#permission-pill").click();
  await page.locator("#mode-menu [data-mode-option='swarm-auto']").click();
  await page.waitForFunction(() => document.querySelector("#permission-pill")?.textContent?.trim() === "swarm-auto", null, { timeout: 5000 });
  if ((await page.locator("#chat").innerText()).includes("model switched")) {
    throw new Error("fake model switched note appeared on mode change");
  }

  // 3. WSL run_command ls must succeed and include README.md from the fixture.
  await prompt.fill("WSL_LS_TEST");
  await prompt.press("Enter");
  await waitUntil(async () => (await page.locator("#chat").innerText()).includes("WSL_LS_TEST_DONE"), "WSL ls turn", 30_000);
  const toolOutputs = await page.locator(".tool-card .tool-output").allTextContents();
  if (toolOutputs.some((text) => text.toLowerCase().includes("escapes"))) {
    throw new Error(`WSL dot path produced escape error: ${JSON.stringify(toolOutputs.slice(-4))}`);
  }
  if (!toolOutputs.some((text) => text.includes("README.md"))) {
    throw new Error(`WSL run_command/list_dir did not list the fixture README.md: ${JSON.stringify(toolOutputs)}`);
  }
  if (!toolOutputs.some((text) => text.includes("hello from WSL fixture"))) {
    throw new Error("WSL read_file './README.md' did not read the fixture file");
  }

  // 3c. Auto session title derived from the first prompt (not the workspace name).
  await waitUntil(async () => {
    const title = await page.locator("#session-title").innerText().catch(() => "");
    const bodyText = await page.locator("#project-tree").innerText().catch(() => "");
    return title.includes("WSL fixture verification") || bodyText.includes("WSL fixture verification");
  }, "auto session title", 12_000);

  // 3d. Models, MCP, Plugins/Skills, Memory, and Settings pages render live.
  for (const check of [
    ["models", "[data-shell-view='models']", "Models"],
    ["mcp", "[data-shell-view='mcp']", "MCP"],
    ["plugins", "[data-shell-view='plugins']", "Plugins"],
    ["memory", "[data-shell-view='memory']", "Memory"],
    ["settings", "[data-shell-view='settings']", "Settings"],
  ]) {
    const [tab, selector, marker] = check;
    await page.locator(`#side-tabs [data-tab='${tab}']`).click();
    await page.locator(selector).waitFor({ state: "visible", timeout: 8000 });
    const pageText = await page.locator(selector).innerText();
    if (!pageText.includes(marker)) throw new Error(`${tab} page missing ${marker}`);
    if (tab === "plugins") {
      await page.locator("[data-plugins-tab='skills']").click();
      await page.locator("[data-plugins-section='skills']").waitFor({ state: "visible", timeout: 5000 });
      await waitUntil(async () => (await page.locator("[data-plugins-section='skills']").innerText()).includes("swarm"), "skills tab built-in swarm", 10_000);
    }
    if (tab === "mcp") {
      await waitUntil(async () => {
        const mcpText = await page.locator(selector).innerText();
        return ["fcode-filesystem", "fcode-git", "fcode-memory"].every((preset) => mcpText.includes(preset));
      }, "MCP page presets", 10_000);
    }
  }
  await page.locator("#side-tabs [data-tab='sessions']").click();
  await page.locator("[data-shell-view='chat']").waitFor({ state: "visible", timeout: 5000 });

  // 4. Image paste -> composer thumbnail/lightbox -> chat bubble preview/lightbox.
  await prompt.evaluate((element, dataUrl) => {
    const bytes = Uint8Array.from(atob(dataUrl.split(",")[1]), (char) => char.charCodeAt(0));
    const file = new File([bytes], "pasted-shot.png", { type: "image/png" });
    const transfer = new DataTransfer();
    transfer.items.add(file);
    const event = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(event, "clipboardData", { value: transfer });
    element.dispatchEvent(event);
  }, PNG_DATA_URL);
  await page.locator("#attachments .attachment-thumb").waitFor({ state: "visible", timeout: 8000 });
  await page.locator("#attachments .attachment-thumb").click();
  await page.locator("#image-lightbox").waitFor({ state: "visible", timeout: 5000 });
  await page.keyboard.press("Escape");
  await page.locator("#image-lightbox").waitFor({ state: "hidden", timeout: 5000 });
  await prompt.fill("LIVE_IMAGE_TEST");
  await prompt.press("Enter");
  await waitUntil(async () => (await page.locator("#chat").innerText()).includes("LIVE_IMAGE_DONE images=1"), "multimodal provider turn", 30_000);
  const chatThumb = page.locator(".message.user .message-image-thumb").last();
  await chatThumb.waitFor({ state: "visible", timeout: 8000 });
  await chatThumb.click();
  await page.locator("#image-lightbox").waitFor({ state: "visible", timeout: 5000 });
  await page.locator("#image-lightbox [data-image-lightbox-close]").last().click();
  await page.locator("#image-lightbox").waitFor({ state: "hidden", timeout: 5000 });

  // 5. Queue: follow-up in compact strip + Send now (steer) through real daemon.
  await prompt.fill("SLOW_FIRST_TURN live slow turn");
  await prompt.press("Enter");
  await page.locator("#stop-button").waitFor({ state: "visible", timeout: 10_000 });
  await prompt.fill("LIVE_STEER_FOLLOWUP");
  await prompt.press("Enter");
  const queueBar = page.locator("#queue-slot .queue-bar");
  await queueBar.waitFor({ state: "visible", timeout: 10_000 });
  const queueBox = await queueBar.boundingBox();
  if (!queueBox || queueBox.height > 60) {
    throw new Error(`queue strip is not compact: ${JSON.stringify(queueBox)}`);
  }
  await queueBar.locator("[data-action='queue-send-now']").click();
  await waitUntil(async () => (await queueBar.count()) === 0, "queue drained after Send now", 20_000);
  await waitUntil(async () => (await page.locator("#chat").innerText()).includes("LIVE_STEER_DONE"), "steer response", 20_000);

  // 5. Tool group stays open across a streaming/render update; mode switch stays silent.
  await prompt.fill("TOOL_GROUP_TEST");
  await prompt.press("Enter");
  await waitUntil(async () => (await page.locator("#chat .tool-group").count()) > 0, "tool group", 20_000);
  await waitUntil(async () => (await page.locator("#chat").innerText()).includes("TOOL_GROUP_TEST_DONE"), "tool group turn done", 20_000);
  const group = page.locator("#chat .tool-group").last();
  await group.locator("> summary").click();
  await waitUntil(() => group.evaluate((element) => element.open === true), "tool group opened");
  await page.waitForTimeout(1200);
  if (!(await group.evaluate((element) => element.open === true))) {
    throw new Error("tool group collapsed on its own");
  }
  await page.locator("#permission-pill").click();
  await page.locator("#mode-menu [data-mode-option='ask']").click();
  await page.waitForFunction(() => document.querySelector("#permission-pill")?.textContent?.trim() === "ask", null, { timeout: 5000 });
  await page.waitForTimeout(500);
  if (!(await group.evaluate((element) => element.open === true))) {
    throw new Error("tool group collapsed after a render update");
  }
  if ((await page.locator("#chat").innerText()).includes("model switched")) {
    throw new Error("fake model switched note appeared after mode switch");
  }

  // 6. Scroll anchoring: long transcript stays put while scrolled up.
  await page.locator("#permission-pill").click();
  await page.locator("#mode-menu [data-mode-option='swarm-auto']").click();
  await page.waitForFunction(() => document.querySelector("#permission-pill")?.textContent?.trim() === "swarm-auto", null, { timeout: 5000 });
  await prompt.fill("LONG_SCROLL_TEST");
  await prompt.press("Enter");
  try {
    await waitUntil(async () => (await page.locator("#chat").innerText()).includes("Line 140:"), "long scroll turn", 30_000);
  } catch (error) {
    const tail = (await page.locator("#chat").innerText().catch(() => "")).slice(-1200);
    const status = await page.locator("#session-status").innerText().catch(() => "");
    throw new Error(`${error.message}; status=${status}; chatTail=${tail}`);
  }
  const chat = page.locator("#chat");
  const metrics = await chat.evaluate((element) => ({
    scrollHeight: element.scrollHeight,
    clientHeight: element.clientHeight,
  }));
  if (metrics.scrollHeight <= metrics.clientHeight + 60) {
    throw new Error(`transcript did not become scrollable: ${JSON.stringify(metrics)}`);
  }
  await chat.evaluate((element) => {
    element.scrollTop = 100;
  });
  await page.waitForTimeout(250);
  const beforeTop = await chat.evaluate((element) => element.scrollTop);
  await page.locator("#permission-pill").click();
  await page.locator("#mode-menu [data-mode-option='plan']").click();
  await page.waitForFunction(() => document.querySelector("#permission-pill")?.textContent?.trim() === "plan", null, { timeout: 5000 });
  await page.waitForTimeout(400);
  const afterTop = await chat.evaluate((element) => element.scrollTop);
  if (Math.abs(afterTop - beforeTop) > 40 || afterTop >= metrics.scrollHeight - metrics.clientHeight - 20) {
    throw new Error(`scroll position jumped while reading: before=${beforeTop} after=${afterTop}`);
  }

  // 6b. Project hover reveals + and starts a new session in that project.
  // A background session poll may refresh the project tree between hover and
  // measurement, so retry the hover until the action box is measurable.
  const projectForHover = page.locator("#project-tree [data-project-node]").first();
  const newSessionAction = projectForHover.locator("[data-project-new-session]");
  let actionBox = null;
  for (let attempt = 0; attempt < 12; attempt += 1) {
    await projectForHover.hover();
    await page.waitForTimeout(120);
    const candidate = await newSessionAction.boundingBox().catch(() => null);
    if (candidate && candidate.width >= 24 && candidate.height >= 24) {
      actionBox = candidate;
      break;
    }
  }
  if (!actionBox) {
    throw new Error("project + action is too small after hover retries");
  }
  await newSessionAction.click();
  await waitUntil(async () => (await page.locator("#session-id").innerText()).includes("draft") || (await page.locator("#session-title").innerText()).toLowerCase().includes("new session") || (await page.locator("#session-title").innerText()).toLowerCase().includes("yeni oturum"), "new session from project + let", 8000);
  if (!(await page.locator("[data-shell-view='chat']").isVisible())) {
    throw new Error("project + did not keep the chat view active");
  }

  // 7. Switch back to This Computer and verify badge sync.
  await page.locator("#environment-pill-sidebar").click();
  await page.locator("#env-menu").waitFor({ state: "visible" });
  await page.locator("#env-menu [data-picker-item='local']").click();
  await waitUntil(async () => (await page.locator("#environment").innerText()).includes("This Computer"), "local sidebar badge");
  await waitUntil(async () => (await page.locator("#environment-deck").innerText()).includes("This Computer"), "local composer badge");

  await page.screenshot({ path: shot, fullPage: true });
  if (errors.length > 0) {
    throw new Error(`webview console errors: ${errors.slice(0, 8).join(" | ")}`);
  }
  if (unexpectedResponses.length > 0) {
    throw new Error(`unexpected 409/5xx responses: ${unexpectedResponses.slice(0, 8).join(" | ")}`);
  }
  console.log(JSON.stringify({ ok: true, distro, wslPath, errors, screenshot: shot }));
  await browser.close();
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
