// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Capture a real WebView2 action sequence at low frame rate for a release GIF.
const { chromium } = require("playwright-core");
const fs = require("node:fs");
const path = require("node:path");

const out = process.argv[2] || "C:/fcode-runtime/frames-desktop-v12";
fs.mkdirSync(out, { recursive: true });

(async () => {
  const browser = await chromium.connectOverCDP("http://127.0.0.1:9222");
  const page = browser.contexts()[0].pages()[0];
  await page.waitForTimeout(5000);
  await page.setViewportSize({ width: 1440, height: 900 });
  if (await page.locator("body").evaluate((element) => element.classList.contains("light"))) {
    await page.click("#theme-toggle");
    await page.waitForTimeout(400);
  }
  let index = 0;
  const shot = async () => {
    index += 1;
    await page.screenshot({ path: path.join(out, `frame-${String(index).padStart(4, "0")}.png`) });
  };
  const burst = async (count, delay) => {
    for (let i = 0; i < count; i += 1) {
      await shot();
      await page.waitForTimeout(delay);
    }
  };

  // Welcome and animated wordmark.
  await burst(12, 220);
  // Inspector / Mission Control.
  await page.click("#inspector-toggle");
  await burst(6, 250);
  await page.click("#inspector-close");
  await page.waitForTimeout(300);
  // Light theme.
  await page.click("#theme-toggle");
  await burst(6, 250);
  await page.click("#theme-toggle");
  await page.waitForTimeout(300);

  // Live engine approval in Ask mode.
  for (let i = 0; i < 4; i += 1) {
    if ((await page.locator("#permission-pill").innerText()).trim().toLowerCase() === "ask") break;
    await page.click("#permission-pill");
    await page.waitForTimeout(150);
  }
  await page.locator("#prompt").fill("Create hello_v12.txt with a one-line greeting, then use read_file to verify it.");
  await page.click("#send");
  let approval = false;
  for (let i = 0; i < 100; i += 1) {
    await shot();
    if (!approval && await page.locator(".approval-card").count()) approval = true;
    if (approval && i > 4) break;
    await page.waitForTimeout(500);
  }
  if (approval) {
    await burst(3, 250);
    await page.click("[data-approval='approve']");
  }
  // Capture the resumed turn and approve any follow-up shell read.
  for (let i = 0; i < 40; i += 1) {
    await shot();
    if (await page.locator("[data-approval='approve']").count()) {
      await page.click("[data-approval='approve']");
    }
    await page.waitForTimeout(500);
    if (!(await page.locator("#stop-button").isVisible().catch(() => false))) break;
  }
  await burst(6, 300);
  await page.screenshot({ path: path.join(out, "final.png") });
  console.log(JSON.stringify({ ok: true, frames: index, approval }));
  await browser.close();
})().catch((error) => { console.error(error); process.exit(1); });
