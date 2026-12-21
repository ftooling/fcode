// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Desktop smoke test over WebView2 CDP. No secrets, no network writes.

const { chromium } = require("playwright-core");

const out = process.argv[2] || "C:/fcode-runtime/screenshots/desktop-v11.png";

(async () => {
  const cdpUrl = process.env.FCODE_E2E_CDP_URL || `http://127.0.0.1:${process.env.FCODE_E2E_CDP_PORT || 9222}`;
  const browser = await chromium.connectOverCDP(cdpUrl);
  const context = browser.contexts()[0];
  const page = context.pages()[0];
  const errors = [];
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("pageerror", (error) => errors.push(String(error)));
  await page.waitForTimeout(6000);
  const body = await page.locator("body").innerText();
  if (body.includes("daemon offline")) {
    throw new Error(`daemon offline in webview: ${body.slice(0, 400)}`);
  }
  const lowerBody = body.toLowerCase();
  const markerGroups = [
    ["fcode"],
    ["projects", "projeler"],
    ["sessions", "oturumlar"],
    ["search", "ara"],
  ];
  for (const group of markerGroups) {
    if (!group.some((marker) => lowerBody.includes(marker))) {
      throw new Error(`missing marker: ${group.join(" / ")}`);
    }
  }
  const title = await page.title();
  if (!title.includes("fcode") || title.includes("desktop ·") || /[0-9a-f]{8}-[0-9a-f]{4}-/i.test(title)) {
    throw new Error(`invalid window title: ${title}`);
  }
  if (lowerBody.includes("f*ccode")) {
    throw new Error("legacy f*ccode wordmark typo detected");
  }
  const wordmark = await page.evaluate(() => ({
    formal: document.querySelector("#wordmark .wordmark-formal")?.textContent?.trim() ?? "",
    playful: document.querySelector("#wordmark .wordmark-playful")?.textContent?.trim() ?? "",
  }));
  if (wordmark.formal !== "fcode" || wordmark.playful !== "f*ckcode") {
    throw new Error(`wordmark faces invalid: ${JSON.stringify(wordmark)}`);
  }
  const picker = await page.locator("#workspace-open").count();
  if (picker !== 1) throw new Error("native folder picker button is missing");
  if ((await page.locator("#prompt").count()) !== 1 || (await page.locator("#workspace-open").count()) !== 1) {
    throw new Error("new compact shell is missing the composer or folder picker");
  }
  const markOk = await page.evaluate(() => {
    const imgs = [...document.querySelectorAll("#brand-lockup img[data-brand^='product-mark']")];
    return imgs.length === 2 && imgs.every((img) => img.complete && img.naturalWidth > 0);
  });
  if (!markOk) {
    throw new Error("brand SVG mark image failed to load inside #brand-lockup");
  }
  if (errors.length > 0) {
    throw new Error(`webview console errors: ${errors.slice(0, 6).join(" | ")}`);
  }
  await page.screenshot({ path: out, fullPage: true });
  console.log(JSON.stringify({ ok: true, errors, screenshot: out, body: body.slice(0, 500) }));
  await browser.close();
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
