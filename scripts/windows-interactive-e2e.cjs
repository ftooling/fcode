// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Live Windows WebView2 + real daemon interactive E2E for v1.0.1.
// Verifies: WSL environment switch + remote browser + run_command ls in WSL,
// composer image paste/lightbox + chat bubble image preview, queue Send now
// (steer), tool group persistence, scroll anchoring, and no fake model switch.

const { chromium } = require("playwright-core");

const PNG_DATA_URL =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8/5+hHgAHggJ/PchI7wAAAABJRU5ErkJggg==";
const distro = process.env.FCODE_E2E_WSL_DISTRO || "";
const wslPath = process.env.FCODE_E2E_WSL_PATH || "";
const shot = process.env.FCODE_E2E_SHOT || "C:/fcode-runtime/screenshots/desktop-v1.0.1-live.png";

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

(async () => {
  if (!distro || !wslPath) {
    throw new Error("FCODE_E2E_WSL_DISTRO and FCODE_E2E_WSL_PATH are required");
  }
  const browser = await chromium.connectOverCDP("http://127.0.0.1:9222");
  const context = browser.contexts()[0];
  const page = context.pages()[0];
  const errors = [];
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

  // 2. Shell-capable mode; switching modes must never produce fake model notes.
  await page.locator("#permission-pill").click();
  await page.locator("#mode-menu [data-mode-option='swarm-auto']").click();
  await page.waitForFunction(() => document.querySelector("#permission-pill")?.textContent?.trim() === "swarm-auto", null, { timeout: 5000 });
  if ((await page.locator("#chat").innerText()).includes("model switched")) {
    throw new Error("fake model switched note appeared on mode change");
  }

  // 3. WSL run_command ls must succeed and include README.md from the fixture.
  const prompt = page.locator("#prompt");
  await prompt.fill("WSL_LS_TEST");
  await prompt.press("Enter");
  await waitUntil(async () => (await page.locator("#chat").innerText()).includes("WSL_LS_TEST_DONE"), "WSL ls turn", 30_000);
  const toolOutputs = await page.locator(".tool-card .tool-output").allTextContents();
  if (!toolOutputs.some((text) => text.includes("README.md"))) {
    throw new Error(`WSL run_command ls did not list the fixture README.md: ${JSON.stringify(toolOutputs)}`);
  }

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
  await waitUntil(async () => (await page.locator("#chat").innerText()).includes("Line 140:"), "long scroll turn", 30_000);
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
  console.log(JSON.stringify({ ok: true, distro, wslPath, errors, screenshot: shot }));
  await browser.close();
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
