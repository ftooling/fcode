// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Real-browser Playwright E2E for the built VitePress documentation site.
// Runs against `vitepress preview` of the actual static build: search index,
// navigation, theme switching, code copy, mobile drawer, links, images,
// console errors, HTTP failures, and horizontal overflow.

import { test, expect } from "playwright/test";

const SITE_ORIGIN = "http://127.0.0.1:4174";
const BASE = `${SITE_ORIGIN}/fcode/`;

function trackPage(page) {
  const errors = [];
  const badResponses = [];
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("response", (response) => {
    if (response.status() >= 400) {
      badResponses.push(`${response.status()} ${response.url()}`);
    }
  });
  return { errors, badResponses };
}

async function expectNoOverflow(page, label) {
  const report = await page.evaluate(() => ({
    document: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    body: document.body.scrollWidth - document.body.clientWidth,
  }));
  expect(report.document, `${label}: document horizontal overflow`).toBeLessThanOrEqual(0);
  expect(report.body, `${label}: body horizontal overflow`).toBeLessThanOrEqual(0);
}

async function brokenImages(page) {
  return page.evaluate(() =>
    [...document.images]
      .map((image) => ({ src: image.src, ok: image.complete && image.naturalWidth > 0 }))
      .filter((item) => !item.ok),
  );
}


test("brand wordmark rests on fcode, reveals f*ckcode with zero layout shift and navigates to /fcode/", async ({ page }) => {
  const tracker = trackPage(page);
  await page.goto(`${BASE}getting-started`, { waitUntil: "networkidle" });
  const wordmark = page.locator(".brand-wordmark");
  await expect(wordmark).toBeVisible();
  await expect(wordmark).toHaveAttribute("aria-label", "fcode");
  await expect(wordmark.locator(".wordmark-formal")).toHaveText("fcode");
  await expect(wordmark.locator(".wordmark-playful")).toHaveText("f*ckcode");
  expect(await page.content()).not.toContain("f*ccode");
  expect(await page.locator("body").innerText()).not.toContain("f*ccode");

  // The navbar title anchor owns navigation to /fcode/.
  const titleLink = page.locator(".VPNavBarTitle .title");
  await expect(titleLink).toHaveAttribute("href", /\/fcode\/$/);

  const beforeBox = await wordmark.boundingBox();
  const beforeScroll = await page.evaluate(() => document.documentElement.scrollWidth);
  await wordmark.hover();
  await expect(wordmark.locator(".wordmark-playful")).toHaveCSS("opacity", "1");
  const hoverBox = await wordmark.boundingBox();
  expect(Math.abs((hoverBox?.width ?? 0) - (beforeBox?.width ?? 0))).toBeLessThanOrEqual(0.5);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(beforeScroll);
  await expectNoOverflow(page, "wordmark reveal");

  await page.mouse.move(0, 0);
  await page.goto(`${BASE}getting-started`, { waitUntil: "networkidle" });
  for (let i = 0; i < 12; i += 1) {
    await page.keyboard.press("Tab");
    if (await page.evaluate(() => document.activeElement?.classList.contains("title"))) break;
  }
  expect(await page.evaluate(() => document.activeElement?.classList.contains("title"))).toBe(true);
  await expect(wordmark.locator(".wordmark-playful")).toHaveCSS("opacity", "1");
  const focusBox = await wordmark.boundingBox();
  expect(Math.abs((focusBox?.width ?? 0) - (beforeBox?.width ?? 0))).toBeLessThanOrEqual(0.5);

  await titleLink.click();
  await expect(page).toHaveURL(/^http:\/\/127\.0\.0\.1:4174\/fcode\/$/);
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
});

test("navbar links back to ftooling.dev and docs render canonical brand tokens and v1.0.5", async ({ page, request }) => {
  const tracker = trackPage(page);
  await page.goto(BASE, { waitUntil: "networkidle" });
  const backlink = page.locator(".VPNavBar a[href='https://ftooling.dev'], .VPNavBar a[href='https://ftooling.dev/']");
  await expect(backlink).toBeVisible();
  await expect(backlink).toContainText("ftooling.dev");
  await expect(page.locator(".VPNavBarMenuLink", { hasText: "v1.0.5" })).toBeVisible();
  await expect(page.locator("html")).toHaveClass(/dark/);

  const brandTokens = await page.evaluate(async () => {
    const css = [...document.styleSheets]
      .flatMap((sheet) => {
        try {
          return [...sheet.cssRules].map((rule) => rule.cssText);
        } catch {
          return [];
        }
      })
      .join("\n")
      .toLowerCase();
    const backlink = document.querySelector(".VPNavBar a[href^='https://ftooling.dev']");
    const logo = document.querySelector(".VPNavBarTitle .logo");
    await document.fonts.ready;
    const archivo = await document.fonts.load('16px "Archivo"', "fcode");
    const plex = await document.fonts.load('14px "IBM Plex Mono"', "fcode");
    return {
      css,
      bodyFont: getComputedStyle(document.body).fontFamily,
      bg: getComputedStyle(document.body).backgroundColor,
      color: getComputedStyle(document.body).color,
      backlinkInk: backlink ? getComputedStyle(backlink).color : "",
      logoSrc: logo ? logo.getAttribute("src") || "" : "",
      archivoLoaded: archivo.length,
      plexLoaded: plex.length,
    };
  });
  expect(brandTokens.css).not.toContain("#58c4dc");
  expect(brandTokens.css).not.toContain("#0f7f96");
  expect(brandTokens.css).not.toContain("fonts.googleapis.com");
  expect(brandTokens.css).not.toContain("cascadia");
  expect(brandTokens.css).toContain("archivo");
  expect(brandTokens.css).toContain("ibm plex mono");
  expect(brandTokens.bodyFont).toContain("Archivo");
  expect(brandTokens.bg).toBe("rgb(9, 13, 18)");
  expect(brandTokens.color).toBe("rgb(244, 245, 247)");
  expect(brandTokens.backlinkInk).toBe("rgb(255, 107, 112)");
  expect(brandTokens.logoSrc).toContain("/fcode/fcode-mark-on-dark.svg");
  expect(brandTokens.archivoLoaded).toBeGreaterThan(0);
  expect(brandTokens.plexLoaded).toBeGreaterThan(0);

  const mascot = await request.get(`${BASE}fcode-mascot.svg`);
  expect(mascot.status()).toBeLessThan(400);
  expect((await mascot.text()).toLowerCase()).not.toContain("#58c4dc");

  await page.locator(".VPSwitchAppearance").click();
  await expect(page.locator("html")).not.toHaveClass(/dark/);
  const lightTokens = await page.evaluate(() => {
    const backlink = document.querySelector(".VPNavBar a[href^='https://ftooling.dev']");
    return {
      bg: getComputedStyle(document.body).backgroundColor,
      color: getComputedStyle(document.body).color,
      backlinkInk: backlink ? getComputedStyle(backlink).color : "",
    };
  });
  expect(lightTokens.bg).toBe("rgb(244, 245, 247)");
  expect(lightTokens.color).toBe("rgb(18, 21, 28)");
  expect(lightTokens.backlinkInk).toBe("rgb(196, 43, 51)");

  for (const path of ["", "getting-started", "standards"]) {
    await page.goto(path ? `${BASE}${path}` : BASE, { waitUntil: "networkidle" });
    await expect(page.locator("body")).toContainText("v1.0.5");
  }
  await expect(page.locator("h1").first()).toContainText("Open Standards");
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
});

test("search opens, returns results, and navigates to mcp and benchmark pages", async ({ page }) => {
  const tracker = trackPage(page);
  await page.goto(BASE, { waitUntil: "networkidle" });
  await expectNoOverflow(page, "home desktop");

  await page.locator(".VPNavBarSearchButton").click();
  const input = page.locator("#localsearch-input");
  await expect(input).toBeVisible();
  await input.fill("mcp");
  const mcpResult = page.locator(".VPLocalSearchBox .result").first();
  await expect(mcpResult).toBeVisible();
  await expect(page.locator(".VPLocalSearchBox .result")).not.toHaveCount(0);
  const mcpHref = await mcpResult.getAttribute("href");
  expect(mcpHref ?? "").toContain("/fcode/");
  await page.locator(".VPLocalSearchBox .result[href*='/fcode/']").first().click();
  await expect(page).toHaveURL(/\/fcode\/[a-z0-9-]+/);
  await expect(page.locator("h1").first()).toBeVisible();

  await page.locator(".VPNavBarSearchButton").click();
  await expect(input).toBeVisible();
  await input.fill("benchmark");
  const benchmarkResult = page.locator(".VPLocalSearchBox .result[href*='/fcode/benchmarks']").first();
  await expect(benchmarkResult).toBeVisible();
  await benchmarkResult.click();
  await expect(page).toHaveURL(/\/fcode\/benchmarks/);
  await expect(page.locator("h1").first()).toContainText(/Benchmark/i);

  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(await brokenImages(page), "broken images").toEqual([]);
  await expectNoOverflow(page, "benchmarks desktop");
});

test("theme toggle, code copy, nav/sidebar navigation, and mobile drawer work", async ({ page }) => {
  const tracker = trackPage(page);
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto(`${BASE}getting-started`, { waitUntil: "networkidle" });
  await expectNoOverflow(page, "getting-started desktop");

  const html = page.locator("html");
  const beforeDark = await html.evaluate((el) => el.classList.contains("dark"));
  await page.locator(".VPSwitchAppearance").click();
  await expect.poll(() => html.evaluate((el) => el.classList.contains("dark"))).not.toBe(beforeDark);
  await page.locator(".VPSwitchAppearance").click();
  await expect.poll(() => html.evaluate((el) => el.classList.contains("dark"))).toBe(beforeDark);

  const copyButton = page.locator("div[class*='language-'] > button.copy").first();
  await expect(copyButton).toBeVisible();
  await copyButton.click();
  await expect(copyButton).toHaveClass(/copied/);

  await page.locator(".VPNavBarMenuLink", { hasText: "CLI & TUI" }).click();
  await expect(page).toHaveURL(/\/fcode\/cli-tui/);
  await expect(page.locator("h1").first()).toBeVisible();

  const sidebarLink = page.locator(".VPSidebarItem .link", { hasText: "Desktop App" }).first();
  await expect(sidebarLink).toBeVisible();
  await sidebarLink.click();
  await expect(page).toHaveURL(/\/fcode\/desktop/);

  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(await brokenImages(page), "broken images").toEqual([]);

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(BASE, { waitUntil: "networkidle" });
  await expectNoOverflow(page, "home mobile");
  const hamburger = page.locator(".VPNavBarHamburger");
  await expect(hamburger).toBeVisible();
  await hamburger.click();
  const screen = page.locator(".VPNavScreen");
  await expect(screen).toBeVisible();
  await expect(screen.locator("a").first()).toBeVisible();
  await expectNoOverflow(page, "mobile drawer open");
  await hamburger.click();
  await expect(screen).toBeHidden();
  await hamburger.click();
  const mobileLink = screen.locator("a[href='/fcode/getting-started'], a[href$='/fcode/getting-started']").first();
  await expect(mobileLink).toBeVisible();
  await mobileLink.click();
  await expect(page).toHaveURL(/\/fcode\/getting-started/);
  await expectNoOverflow(page, "mobile getting-started");
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
});

test("all internal links, images, and page resources resolve without errors", async ({ page, request }) => {
  const tracker = trackPage(page);
  const pages = [
    "",
    "getting-started",
    "cli-tui",
    "desktop",
    "swarm",
    "providers",
    "extensions",
    "memory",
    "security",
    "benchmarks",
    "standards",
    "harness-bridges",
    "contributing",
  ];
  const seenLinks = new Set();
  const seenAssets = new Set();
  for (const path of pages) {
    const url = path ? `${BASE}${path}` : BASE;
    const response = await request.get(url);
    expect(response.status(), `${url} status`).toBeLessThan(400);
    const html = await response.text();
    for (const match of html.matchAll(/(?:href|src)="([^"]+)"/g)) {
      const value = match[1];
      if (!value || value.startsWith("#") || value.startsWith("data:") || value.startsWith("mailto:")) continue;
      if (value.startsWith("http://") || value.startsWith("https://")) {
        if (value.startsWith(SITE_ORIGIN)) {
          if (value.includes("/fcode/")) seenLinks.add(value.split("#")[0]);
        }
        continue;
      }
      const resolved = new URL(value, url).href;
      if (resolved.includes("/assets/") || /\.(png|jpe?g|gif|svg|ico|webp|woff2?|css|js)(\?|$)/i.test(resolved)) {
        if (resolved.startsWith(SITE_ORIGIN)) seenAssets.add(resolved);
      } else if (resolved.startsWith(BASE)) {
        seenLinks.add(resolved.split("#")[0]);
      }
    }
    await page.goto(url, { waitUntil: "networkidle" });
    expect(await brokenImages(page), `${url} broken images`).toEqual([]);
    await expectNoOverflow(page, `${url} desktop`);
  }
  for (const link of seenLinks) {
    const response = await request.get(link);
    expect(response.status(), `internal link ${link}`).toBeLessThan(400);
  }
  for (const asset of seenAssets) {
    const response = await request.get(asset);
    expect(response.status(), `asset ${asset}`).toBeLessThan(400);
  }
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
});
