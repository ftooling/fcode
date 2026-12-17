// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

const { chromium } = require("playwright-core");

(async () => {
  const browser = await chromium.connectOverCDP("http://127.0.0.1:9222");
  const context = browser.contexts()[0];
  const page = context.pages()[0];
  const errors = [];
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("pageerror", (error) => errors.push(String(error)));
  await page.waitForTimeout(4500);

  const reasoning = page.locator("details.reasoning summary").first();
  if (await reasoning.count()) {
    await reasoning.click();
    await page.waitForTimeout(300);
  }

  const body = await page.locator("body").innerText();
  if (body.includes("daemon offline")) {
    throw new Error(`daemon offline in webview: ${body.slice(0, 400)}`);
  }
  for (const marker of ["fcode", "Swarm", "Sessions"]) {
    if (!body.includes(marker)) throw new Error(`missing marker: ${marker}`);
  }
  const hasChat = /edit_file|hello new|swarm demo|agent is working/.test(body);
  if (!hasChat) throw new Error(`no live transcript rendered: ${body.slice(0, 600)}`);

  await page.screenshot({
    path: "C:/fcode-runtime/screenshots/desktop-swarm.png",
    fullPage: true,
  });

  const diff = page.getByRole("button", { name: "Diff", exact: true });
  if (await diff.count()) {
    await diff.first().click();
    await page.waitForTimeout(900);
    await page.screenshot({
      path: "C:/fcode-runtime/screenshots/desktop-chat-diff.png",
      fullPage: true,
    });
  }

  const reasoningSession = page
    .locator(".side-item")
    .filter({ hasText: "Explain in three concise bullets" })
    .first();
  if (await reasoningSession.count()) {
    await reasoningSession.click();
    await page.waitForTimeout(1600);
    await page.evaluate(() => {
      document.querySelectorAll("details.reasoning").forEach((element) => {
        element.open = true;
      });
    });
    await page.waitForTimeout(400);
    const swarm = page.getByRole("button", { name: "Swarm", exact: true });
    if (await swarm.count()) {
      await swarm.last().click();
      await page.waitForTimeout(300);
    }
    await page.screenshot({
      path: "C:/fcode-runtime/screenshots/desktop-reasoning.png",
      fullPage: true,
    });
  }

  await page.screenshot({
    path: "C:/fcode-runtime/screenshots/desktop-printwindow-source.png",
    fullPage: true,
  });

  console.log(
    JSON.stringify(
      {
        title: await page.title(),
        errors,
        body: body.slice(0, 900),
      },
      null,
      2,
    ),
  );
  await browser.close();
  if (errors.length) process.exit(1);
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
