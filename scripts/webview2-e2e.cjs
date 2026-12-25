// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Real WebView2 CDP E2E for the shipped Windows desktop binary. This is not the
// browser mock: it talks to the live Rust daemon, exercises the real approval
// gate, and captures release screenshots.

const { chromium } = require("playwright-core");

const shots = "C:/fcode-runtime/screenshots";
const stamp = new Date().toISOString().replaceAll(":", "").replace(/\..+/, "Z");

async function audit(page, label) {
  const report = await page.evaluate(() => {
    const visible = (element) => {
      if (!element.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false;
      const rect = element.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0;
    };
    const interactive = [...document.querySelectorAll("button, [role='button'], input, textarea, select, a[href]")]
      .filter(visible)
      .map((element) => {
        const rect = element.getBoundingClientRect();
        return {
          id: element.id,
          text: (element.getAttribute("aria-label") || element.textContent || "").trim().slice(0, 32),
          x: rect.x, y: rect.y, right: rect.right, bottom: rect.bottom, w: rect.width, h: rect.height,
        };
      });
    const tiny = interactive.filter((item) => item.w < 22 || item.h < 22);
    const offscreen = interactive.filter((item) => item.x < -1 || item.y < -1 || item.right > window.innerWidth + 1 || item.bottom > window.innerHeight + 1);
    const overlaps = [];
    for (let a = 0; a < interactive.length; a += 1) {
      for (let b = a + 1; b < interactive.length; b += 1) {
        const left = interactive[a], right = interactive[b];
        if (Math.min(left.right, right.right) - Math.max(left.x, right.x) > 4
          && Math.min(left.bottom, right.bottom) - Math.max(left.y, right.y) > 4) {
          overlaps.push(`${left.id || left.text} <> ${right.id || right.text}`);
        }
      }
    }
    return {
      overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      tiny, offscreen, overlaps,
    };
  });
  if (report.overflow > 0) throw new Error(`${label}: horizontal overflow ${report.overflow}`);
  if (report.tiny.length) throw new Error(`${label}: tiny targets ${JSON.stringify(report.tiny)}`);
  if (report.offscreen.length) throw new Error(`${label}: offscreen ${JSON.stringify(report.offscreen)}`);
  if (report.overlaps.length) throw new Error(`${label}: overlaps ${JSON.stringify(report.overlaps)}`);
  console.log(`AUDIT_OK ${label}`);
}

function selectAppPage(context) {
  const pages = context.pages();
  return (
    pages.find((candidate) => {
      const url = candidate.url();
      return url.includes("tauri.localhost") || url.startsWith("http://localhost") || url.startsWith("http://127.0.0.1");
    }) ?? pages[0]
  );
}

(async () => {
  const browser = await chromium.connectOverCDP("http://127.0.0.1:9222");
  const context = browser.contexts()[0];
  const page = selectAppPage(context);
  const errors = [];
  const unexpectedResponses = [];
  page.on("response", (response) => {
    const status = response.status();
    if (status === 409 || status >= 500) {
      unexpectedResponses.push(`${status} ${response.request().method()} ${response.url()}`);
    }
  });
  page.on("console", (message) => { if (message.type() === "error") errors.push(message.text()); });
  page.on("pageerror", (error) => errors.push(String(error)));
  await page.waitForTimeout(6000);
  await page.evaluate(() => localStorage.setItem("fcode-theme", "dark"));
  await page.reload({ waitUntil: "networkidle" });
  await page.waitForTimeout(4000);
  const body = await page.locator("body").innerText();
  if (body.includes("daemon offline")) throw new Error(`daemon offline: ${body.slice(0, 500)}`);
  const lower = body.toLowerCase();
  for (const marker of ["fcode", "projects", "sessions", "search", "swarm idle"]) {
    if (!lower.includes(marker)) throw new Error(`missing marker: ${marker}`);
  }
  if ((await page.locator("#prompt").count()) !== 1) throw new Error("composer missing");
  if ((await page.locator("#workspace-open").count()) !== 1) throw new Error("native folder picker missing");
  await audit(page, "webview2 1440");
  await page.screenshot({ path: `${shots}/desktop-v12-welcome-${stamp}.png` });

  await page.setViewportSize({ width: 1120, height: 760 });
  await page.waitForTimeout(400);
  await audit(page, "webview2 1120");
  await page.setViewportSize({ width: 960, height: 700 });
  await page.waitForTimeout(400);
  await audit(page, "webview2 960");
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.waitForTimeout(400);

  await page.click("#inspector-toggle");
  await page.waitForTimeout(600);
  if (!(await page.locator("#app").evaluate((element) => element.classList.contains("inspector-open")))) {
    throw new Error("inspector did not open");
  }
  if ((await page.locator("#inspector-body").innerText()).length < 5) throw new Error("inspector body empty");
  await page.screenshot({ path: `${shots}/desktop-v12-mission-${stamp}.png` });
  await page.click("#inspector-close");

  await page.click("#theme-toggle");
  await page.waitForTimeout(400);
  if (!(await page.locator("body").evaluate((element) => element.classList.contains("light")))) {
    throw new Error("light theme did not apply");
  }
  await page.screenshot({ path: `${shots}/desktop-v12-light-${stamp}.png` });
  await page.evaluate(() => localStorage.setItem("fcode-theme", "dark"));
  await page.reload({ waitUntil: "networkidle" });
  await page.waitForTimeout(3500);

  // Live engine approval: switch to Ask, request a real file write, then allow it.
  for (let index = 0; index < 4; index += 1) {
    const mode = (await page.locator("#permission-pill").innerText()).trim().toLowerCase();
    if (mode === "ask") break;
    await page.click("#permission-pill");
    await page.waitForTimeout(200);
  }
  await page.locator("#prompt").fill("Use write_file to create e2e-approval.txt containing exactly: approved by live E2E");
  await page.click("#send");
  let approval = null;
  for (let index = 0; index < 90; index += 1) {
    if (await page.locator(".approval-card").count()) {
      approval = await page.locator(".approval-card").innerText();
      break;
    }
    await page.waitForTimeout(1000);
  }
  if (!approval) throw new Error("live engine approval card did not appear");
  console.log(`APPROVAL_CARD ${approval.replaceAll("\n", " | ").slice(0, 220)}`);
  await page.screenshot({ path: `${shots}/desktop-v12-approval-${stamp}.png` });
  await page.click("[data-approval='approve']");
  for (let index = 0; index < 30; index += 1) {
    if (await page.locator("[data-approval='approve']").count()) {
      await page.click("[data-approval='approve']");
    }
    await page.waitForTimeout(1000);
    const transcript = await page.locator("#chat").innerText();
    if (transcript.includes("e2e-approval.txt") && transcript.includes("ok")) break;
  }
  const resolved = await page.locator(".approval-card").innerText().catch(() => "");
  if (resolved && !/approved/.test(resolved)) throw new Error(`approval did not resolve: ${resolved}`);
  await page.screenshot({ path: `${shots}/desktop-v12-approved-${stamp}.png` });

  if (errors.length) throw new Error(`webview console errors: ${errors.slice(0, 5).join(" | ")}`);
  if (unexpectedResponses.length) throw new Error(`unexpected 409/5xx responses: ${unexpectedResponses.slice(0, 5).join(" | ")}`);
  console.log(JSON.stringify({ ok: true, stamp, approval: approval.slice(0, 200), errors }));
  await browser.close();
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
