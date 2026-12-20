// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Live WebView2 CDP verification for the upgraded v1.0.3 Windows app:
// project hover actions stay inside the row/sidebar, first-click Model and
// Environment popovers stay inside the viewport, @ mentions scroll, and the
// top-right update pill detects, downloads, and SHA-256 verifies mock v1.0.4.

const { chromium } = require("playwright-core");

const expectVersion = process.env.FCODE_E2E_UPDATE_EXPECT || "";
const cdpUrl = process.env.FCODE_E2E_CDP_URL || "http://127.0.0.1:9222";
const shot = process.env.FCODE_E2E_SHOT || "C:/fcode-runtime/screenshots/desktop-v1.0.3-update.png";

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

async function waitUntil(fn, label, timeoutMs = 20000) {
  const deadline = Date.now() + timeoutMs;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const value = await fn();
      if (value) return value;
    } catch (error) {
      lastError = error;
    }
    await new Promise((resolve) => setTimeout(resolve, 150));
  }
  throw new Error(`timeout waiting for ${label}${lastError ? `: ${lastError}` : ""}`);
}

async function boundsInside(page, selector, label) {
  const rect = await page.locator(selector).evaluate((node) => {
    const r = node.getBoundingClientRect();
    return {
      left: r.left,
      right: r.right,
      top: r.top,
      bottom: r.bottom,
      width: r.width,
      height: r.height,
      vw: window.innerWidth,
      vh: window.innerHeight,
    };
  });
  assert(rect.width > 0 && rect.height > 0, `${label} is empty`);
  assert(rect.left >= 7, `${label} left ${rect.left} < 8`);
  assert(rect.top >= 7, `${label} top ${rect.top} < 8`);
  assert(rect.right <= rect.vw - 7, `${label} right ${rect.right} > viewport ${rect.vw}`);
  assert(rect.bottom <= rect.vh - 7, `${label} bottom ${rect.bottom} > viewport ${rect.vh}`);
  return rect;
}

(async () => {
  const browser = await chromium.connectOverCDP(cdpUrl);
  const context = browser.contexts()[0];
  const page = context.pages()[0];
  const errors = [];
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("pageerror", (error) => errors.push(String(error)));

  await page.setViewportSize({ width: 1200, height: 760 });
  await page.waitForTimeout(3000);
  await waitUntil(() => page.locator("#prompt").count(), "composer");
  const onboardingSkip = page.locator("[data-onboarding-skip]");
  if (await onboardingSkip.isVisible().catch(() => false)) {
    await onboardingSkip.click();
    await page.waitForTimeout(300);
  }

  // 1. Hover actions stay inside the project row pill and sidebar border.
  const row = page.locator("#project-tree .project-row").first();
  await row.waitFor({ state: "visible", timeout: 10000 });
  await row.hover();
  await page.waitForTimeout(250);
  const geometry = await row.evaluate((element) => {
    const rect = (node) => node.getBoundingClientRect();
    const rowNode = element;
    const plus = element.querySelector("[data-project-new-session]");
    const more = element.querySelector("[data-project-menu]");
    const sidebar = document.querySelector("#sidebar");
    return {
      row: rect(rowNode).toJSON(),
      plus: plus ? rect(plus).toJSON() : null,
      more: more ? rect(more).toJSON() : null,
      sidebar: rect(sidebar).toJSON(),
    };
  });
  assert(geometry.plus && geometry.more, "project hover actions are missing");
  assert(geometry.plus.right <= geometry.row.right + 1, `project + right ${geometry.plus.right} > row ${geometry.row.right}`);
  assert(geometry.more.right <= geometry.row.right + 1, `project more right ${geometry.more.right} > row ${geometry.row.right}`);
  assert(geometry.more.right <= geometry.sidebar.right - 3, `project more right ${geometry.more.right} exceeds sidebar ${geometry.sidebar.right}`);

  // 2. First click on Model and Environment pickers stays inside the viewport.
  await page.click("#model-button");
  await page.locator("#model-menu").waitFor({ state: "visible" });
  await page.waitForTimeout(200);
  await boundsInside(page, "#model-menu", "first-click model-menu");
  await page.keyboard.press("Escape");

  await page.click("#environment-pill");
  await page.locator("#env-menu").waitFor({ state: "visible" });
  await page.waitForTimeout(200);
  await boundsInside(page, "#env-menu", "first-click env-menu");
  await page.keyboard.press("Escape");

  // 3. @ mentions picker lists enough git files and scrolls with wheel and keys.
  const prompt = page.locator("#prompt");
  await prompt.click();
  await prompt.type("@");
  const mentionMenu = page.locator("#mention-menu");
  await mentionMenu.waitFor({ state: "visible", timeout: 15000 });
  await waitUntil(async () => (await mentionMenu.locator("[data-mention-file]").count()) >= 15, "15+ mention files", 15000);
  const mentionMetrics = await mentionMenu.evaluate((el) => ({
    clientHeight: el.clientHeight,
    scrollHeight: el.scrollHeight,
    overflowY: getComputedStyle(el).overflowY,
  }));
  assert(mentionMetrics.scrollHeight > mentionMetrics.clientHeight, "mention picker is not scrollable");
  assert(mentionMetrics.overflowY === "auto", `mention picker overflow is ${mentionMetrics.overflowY}`);
  await mentionMenu.hover();
  await page.mouse.wheel(0, 220);
  await waitUntil(() => mentionMenu.evaluate((el) => el.scrollTop > 0), "mention wheel scroll", 5000);
  await mentionMenu.evaluate((el) => { el.scrollTop = 0; });
  await prompt.focus();
  for (let index = 0; index < 12; index += 1) {
    await page.keyboard.press("ArrowDown");
  }
  const activeScroll = await mentionMenu.evaluate((el) => {
    const active = el.querySelector(".mention-item.active");
    const r = active.getBoundingClientRect();
    const m = el.getBoundingClientRect();
    return { scrollTop: el.scrollTop, top: r.top, bottom: r.bottom, menuTop: m.top, menuBottom: m.bottom };
  });
  assert(activeScroll.scrollTop > 0, "mention keyboard navigation did not scroll the list");
  assert(activeScroll.top >= activeScroll.menuTop - 1 && activeScroll.bottom <= activeScroll.menuBottom + 1, "active mention is clipped");
  await page.keyboard.press("Escape");

  // 4. Top-right update pill detects the mock v1.0.4 release and verifies it.
  if (expectVersion) {
    const pill = page.locator("#update-pill");
    await waitUntil(() => pill.isVisible(), "update pill", 20000);
    const label = (await pill.innerText()).trim();
    assert(label.includes(expectVersion), `update pill label '${label}' missing ${expectVersion}`);
    const pillBox = await pill.boundingBox();
    const viewport = page.viewportSize();
    assert(pillBox && pillBox.x + pillBox.width <= viewport.width - 4, "update pill is clipped off-screen");
    await pill.click();
    await waitUntil(async () => (await pill.getAttribute("data-update-ready")) === "true", "verified update staging", 20000);
    const readyLabel = (await pill.innerText()).trim().toLowerCase();
    assert(readyLabel.includes("restart") || readyLabel.includes("yeniden"), `unexpected restart label: ${readyLabel}`);
  }

  assert(errors.length === 0, `consoleErrors: ${errors.slice(0, 5).join(" | ")}`);
  await page.screenshot({ path: shot, fullPage: true });
  console.log(JSON.stringify({
    ok: true,
    consoleErrors: errors,
    mentionOptions: await mentionMenu.locator("[data-mention-file]").count().catch(() => 0),
    updatePill: expectVersion ? (await page.locator("#update-pill").innerText()).trim() : null,
    screenshot: shot,
  }));
  await browser.close();
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
