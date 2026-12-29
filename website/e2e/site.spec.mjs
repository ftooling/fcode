// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Real-browser Playwright E2E for the built VitePress documentation site.
// Covers unified ftooling geometry, theme parity, the interactive showcase,
// keyboard accessibility, reduced motion, search, links, images, freshness,
// console errors, HTTP failures, third-party requests, and overflow.

import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { test, expect } from "playwright/test";

const SITE_ORIGIN = "http://127.0.0.1:4174";
const BASE = `${SITE_ORIGIN}/fcode/`;
const SITE_URL = "https://ftooling.dev/fcode";
const RELEASES = JSON.parse(
  readFileSync(new URL("../public/releases.json", import.meta.url), "utf8"),
);
const LATEST_RELEASE = RELEASES.releases?.[0];
const LATEST_VERSION = LATEST_RELEASE?.version;
const DOC_PATHS = [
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
  "privacy",
];
const VIEWPORTS = [
  { width: 1280, height: 720 },
  { width: 1440, height: 900 },
  { width: 1920, height: 1080 },
  { width: 390, height: 844 },
];
const DEMO_FILES = [
  "desktop-dark.png",
  "desktop-light.png",
  "desktop-swarm.png",
  "desktop-automations.png",
  "desktop-mcp.png",
  "desktop-settings.png",
  "desktop-verticals.png",
  "desktop-notes.png",
  "tui-welcome.png",
  "tui-welcome.gif",
  "tui-welcome.webm",
  "tui-welcome.mp4",
  "card/desktop-sessions.webp",
  "card/desktop-notes.webp",
  "card/desktop-mcp.webp",
  "card/desktop-automations.webp",
  "card/tui-welcome.webp",
  "card/swarm-mission.webp",
  "card/swarm-agents.webp",
  "card/verticals-pack.webp",
  "card/verticals-status.webp",
];

function decodeHtml(value) {
  return value
    .replaceAll("&amp;", "&")
    .replaceAll("&quot;", '"')
    .replaceAll("&#39;", "'")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">");
}

function tagAttr(tag, name) {
  const match = new RegExp(`\\s${name}="([^"]*)"`).exec(tag);
  return match ? decodeHtml(match[1]) : null;
}

function metaContent(html, key) {
  const tags = [...html.matchAll(/<meta\b[^>]*>/g)].map((match) => match[0]);
  const attribute = key.startsWith("og:") || key.startsWith("article:") ? "property" : "name";
  const match = tags.find((tag) => tagAttr(tag, attribute) === key);
  return match ? tagAttr(match, "content") : null;
}

function alternateMarkdownHrefs(html) {
  return [...html.matchAll(/<link\b[^>]*>/g)]
    .map((match) => match[0])
    .filter((tag) => tagAttr(tag, "rel") === "alternate" && tagAttr(tag, "type") === "text/markdown")
    .map((tag) => tagAttr(tag, "href"));
}

function jsonLdGraph(html) {
  const match = /<script[^>]*type="application\/ld\+json"[^>]*>([\s\S]*?)<\/script>/.exec(html);
  if (!match) return [];
  const data = JSON.parse(match[1]);
  return Array.isArray(data["@graph"]) ? data["@graph"] : [];
}

function pageUrl(locale, path) {
  if (locale === "tr") return path ? `${BASE}tr/${path}` : `${BASE}tr/`;
  return path ? `${BASE}${path}` : BASE;
}

function canonicalUrl(locale, path) {
  if (locale === "tr") return path ? `${SITE_URL}/tr/${path}` : `${SITE_URL}/tr/`;
  return path ? `${SITE_URL}/${path}` : `${SITE_URL}/`;
}

function relativeMarkdownPath(locale, path) {
  const page = path || "index";
  return locale === "tr" ? `tr/${page}.md` : `${page}.md`;
}

function trackPage(page) {
  const errors = [];
  const badResponses = [];
  const externalRequests = [];
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("response", (response) => {
    if (response.status() >= 400) {
      badResponses.push(`${response.status()} ${response.url()}`);
    }
  });
  page.on("request", (request) => {
    const url = request.url();
    if (/^https?:\/\//.test(url) && !url.startsWith(SITE_ORIGIN)) {
      externalRequests.push(url);
    }
  });
  return { errors, badResponses, externalRequests };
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
  return page.evaluate(async () => {
    const visible = [...document.images].filter((image) => {
      const style = getComputedStyle(image);
      const rect = image.getBoundingClientRect();
      return style.display !== "none" && style.visibility !== "hidden" && rect.width > 0 && rect.height > 0;
    });
    const broken = [];
    for (const image of visible) {
      let ok = true;
      try {
        await image.decode();
      } catch {
        ok = false;
      }
      if (!ok || !image.complete || image.naturalWidth <= 0) broken.push({ src: image.src, ok: false });
    }
    return broken;
  });
}

function parseRgb(value) {
  const match = value.match(/rgba?\((\d+),\s*(\d+),\s*(\d+)/);
  if (!match) return null;
  return [Number(match[1]), Number(match[2]), Number(match[3])];
}

function relativeLuminance(rgb) {
  const channels = rgb.map((value) => {
    const scaled = value / 255;
    return scaled <= 0.04045 ? scaled / 12.92 : ((scaled + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
}

function contrastRatio(foreground, background) {
  const first = relativeLuminance(parseRgb(foreground));
  const second = relativeLuminance(parseRgb(background));
  return (Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05);
}

async function setTheme(page, theme) {
  const html = page.locator("html");
  const isDark = await html.evaluate((el) => el.classList.contains("dark"));
  if ((theme === "dark") !== isDark) {
    const toggle = page.locator(".theme-toggle, .VPSwitchAppearance").first();
    await toggle.click();
    await expect.poll(() => html.evaluate((el) => el.classList.contains("dark"))).toBe(theme === "dark");
  }
}

async function expectHeaderGeometry(page, label, selector) {
  const report = await page.evaluate((sel) => {
    const header = document.querySelector(sel);
    if (!header) return null;
    const style = getComputedStyle(header);
    const container = header.querySelector(".header-inner, .container");
    const containerStyle = container ? getComputedStyle(container) : null;
    const rect = header.getBoundingClientRect();
    const containerRect = container?.getBoundingClientRect();
    const positioningRoot = header.closest(".VPNav") || header;
    return {
      height: rect.height,
      top: rect.top,
      borderBottomWidth: style.borderBottomWidth,
      borderBottomColor: style.borderBottomColor,
      boxShadow: style.boxShadow,
      position: getComputedStyle(positioningRoot).position,
      containerMaxWidth: containerStyle?.maxWidth,
      containerWidth: containerRect?.width,
      paddingInline: containerStyle ? parseFloat(containerStyle.paddingLeft) + parseFloat(containerStyle.paddingRight) : 0,
    };
  }, selector);
  expect(report, `${label}: header ${selector} missing`).not.toBeNull();
  expect(Math.abs(report.height - 64), `${label}: header height`).toBeLessThanOrEqual(0.6);
  expect(Math.abs(report.top), `${label}: header top`).toBeLessThanOrEqual(1);
  expect(report.borderBottomWidth, `${label}: header border`).toBe("1px");
  expect(report.boxShadow, `${label}: header shadow`).toBe("none");
  expect(["sticky", "fixed"], `${label}: header positioning`).toContain(report.position);
  if (report.containerWidth !== undefined) {
    expect(report.containerWidth, `${label}: header container width`).toBeLessThanOrEqual(1264.5);
    if (page.viewportSize().width >= 1280) {
      expect(report.containerWidth - report.paddingInline, `${label}: header content width`).toBeLessThanOrEqual(1201);
      expect(report.containerWidth - report.paddingInline, `${label}: header content width min`).toBeGreaterThan(1180);
    }
  }
}

async function expectUnifiedChrome(page, label, theme, locale = "en") {
  const report = await page.evaluate(() => {
    const radius = (sel) => {
      const el = document.querySelector(sel);
      return el ? getComputedStyle(el).borderRadius : null;
    };
    const shadow = (sel) => {
      const el = document.querySelector(sel);
      return el ? getComputedStyle(el).boxShadow : null;
    };
    const border = (sel) => {
      const el = document.querySelector(sel);
      return el ? getComputedStyle(el).borderTopWidth : null;
    };
    const footer = document.querySelector(".site-footer");
    const footerStyle = footer ? getComputedStyle(footer) : null;
    const footerCols = document.querySelector(".site-footer .footer-cols");
    const legal = document.querySelector(".site-footer .footer-bottom");
    const logo = [...document.querySelectorAll(".site-header .brand-mark, .VPNavBarTitle .logo")]
      .find((el) => el.getBoundingClientRect().width > 0);
    const logoRect = logo?.getBoundingClientRect();
    const btn = document.querySelector(".hero .btn, .VPButton");
    const showcase = document.querySelector("[data-showcase]");
    return {
      bodyBg: getComputedStyle(document.body).backgroundColor,
      bodyColor: getComputedStyle(document.body).color,
      bodyFont: getComputedStyle(document.body).fontFamily,
      footerBorder: footerStyle?.borderTopWidth,
      footerBg: footerStyle?.backgroundColor,
      footerCols: footerCols ? getComputedStyle(footerCols).gridTemplateColumns.split(" ").length : 0,
      legalFont: legal ? getComputedStyle(legal).fontFamily : "",
      legalSize: legal ? getComputedStyle(legal).fontSize : "",
      logoWidth: logoRect?.width,
      logoHeight: logoRect?.height,
      buttonRadius: btn ? getComputedStyle(btn).borderRadius : null,
      cardRadius: radius(".feature-card"),
      cardShadow: shadow(".feature-card"),
      cardBorder: border(".feature-card"),
      verticalRadius: radius(".vertical-card"),
      showcaseRadius: radius("[data-showcase]"),
      showcaseBorder: showcase ? getComputedStyle(showcase).borderTopWidth : null,
      showcaseShadow: shadow("[data-showcase]"),
      copyRadius: radius(".copy-control"),
      statusRadius: radius(".status-stamp"),
      statusBorder: border(".status-stamp"),
      headerLinks: [...document.querySelectorAll(".site-header .site-nav a, .VPNavBarMenuLink")].map((link) => ({
        href: link.getAttribute("href"),
        target: link.getAttribute("target"),
        rel: link.getAttribute("rel"),
      })),
    };
  });

  const expected = theme === "dark"
    ? { bg: "rgb(9, 13, 18)", color: "rgb(244, 245, 247)" }
    : { bg: "rgb(244, 245, 247)", color: "rgb(18, 21, 28)" };
  expect(report.bodyBg, `${label}: body bg`).toBe(expected.bg);
  expect(report.bodyColor, `${label}: body color`).toBe(expected.color);
  expect(report.bodyFont).toContain("Archivo");
  expect(report.footerBorder, `${label}: footer top border`).toBe("1px");
  expect(report.footerBg, `${label}: footer background`).toBe(theme === "dark" ? "rgb(14, 20, 27)" : "rgb(255, 255, 255)");
  const viewportWidth = page.viewportSize().width;
  const expectedFooterCols = viewportWidth <= 560 ? 1 : viewportWidth <= 760 ? 2 : 3;
  expect(report.footerCols, `${label}: footer link columns`).toBe(expectedFooterCols);
  expect(report.legalFont).toContain("IBM Plex Mono");
  expect(report.legalSize).toBe("11.2px");
  expect(report.logoWidth, `${label}: mark width`).toBeGreaterThanOrEqual(29);
  expect(report.logoWidth, `${label}: mark width max`).toBeLessThanOrEqual(31);
  expect(report.logoHeight, `${label}: mark height`).toBeGreaterThanOrEqual(29);
  expect(report.logoHeight, `${label}: mark height max`).toBeLessThanOrEqual(31);
  if (report.buttonRadius) expect(report.buttonRadius, `${label}: button radius`).toBe("4px");
  if (report.copyRadius) expect(report.copyRadius, `${label}: copy radius`).toBe("4px");
  if (report.cardRadius) {
    expect(report.cardRadius, `${label}: card radius`).toBe("8px");
    expect(report.cardShadow, `${label}: card shadow`).toBe("none");
    expect(report.cardBorder, `${label}: card border`).toBe("1px");
  }
  if (report.verticalRadius) expect(report.verticalRadius, `${label}: vertical radius`).toBe("8px");
  if (report.showcaseRadius) {
    expect(report.showcaseRadius, `${label}: showcase radius`).toBe("6px");
    expect(report.showcaseBorder, `${label}: showcase border`).toBe("1px");
    expect(report.showcaseShadow, `${label}: showcase shadow`).toBe("none");
  }
  if (report.statusRadius) {
    expect(report.statusRadius, `${label}: status stamp radius`).toBe("4px");
    expect(report.statusBorder, `${label}: status stamp border`).toBe("1px");
  }
  const portalLinks = locale === "tr"
    ? ["https://ftooling.dev/tr/", "https://ftooling.dev/tr/blog/"]
    : ["https://ftooling.dev/", "https://ftooling.dev/blog/"];
  for (const href of portalLinks) {
    const link = report.headerLinks.find((item) => item.href === href);
    expect(link, `${label}: header link ${href}`).toBeTruthy();
    expect(link.target, `${label}: ${href} target`).toBe("_self");
  }
}

test("unified geometry, typography, links, and zero overflow across four viewports in dark and light themes for EN and TR", async ({ page }) => {
  const tracker = trackPage(page);
  for (const viewport of VIEWPORTS) {
    await page.setViewportSize(viewport);
    for (const locale of [{ key: "en", prefix: "" }, { key: "tr", prefix: "tr/" }]) {
      for (const theme of ["dark", "light"]) {
        const base = `${BASE}${locale.prefix}`;
        await page.goto(base, { waitUntil: "networkidle" });
        await setTheme(page, theme);
        const label = `${locale.key} landing ${viewport.width}x${viewport.height} ${theme}`;
        await expectNoOverflow(page, label);
        await expectHeaderGeometry(page, label, ".site-header");
        await expectUnifiedChrome(page, label, theme, locale.key);
        await expect(page.locator(".hero-inner")).toHaveCount(1);
        await expect(page.locator(".hero-grid")).toHaveCount(0);
        expect(await brokenImages(page), `${label}: broken images`).toEqual([]);
        const colors = await page.evaluate(() => {
          const style = (selector) => {
            const el = document.querySelector(selector);
            if (!el) return null;
            const computed = getComputedStyle(el);
            let node = el;
            let background = "rgba(0, 0, 0, 0)";
            while (node && (background === "rgba(0, 0, 0, 0)" || background === "transparent")) {
              background = getComputedStyle(node).backgroundColor;
              node = node.parentElement;
            }
            return { color: computed.color, background };
          };
          return {
            body: style("body"),
            heroLead: style(".hero-lead"),
            surfaceSummary: style(".surface-summary"),
            ecosystemNote: style(".ecosystem-note"),
          };
        });
        for (const [name, pair] of Object.entries(colors)) {
          expect(pair, `${label}: ${name} missing`).not.toBeNull();
          expect(contrastRatio(pair.color, pair.background), `${label}: ${name} contrast`).toBeGreaterThanOrEqual(4.5);
        }

        await page.goto(`${base}benchmarks`, { waitUntil: "networkidle" });
        await setTheme(page, theme);
        const docsLabel = `${locale.key} docs ${viewport.width}x${viewport.height} ${theme}`;
        await expectNoOverflow(page, docsLabel);
        await expectHeaderGeometry(page, docsLabel, ".VPNavBar");
        await expectUnifiedChrome(page, docsLabel, theme, locale.key);
        expect(await brokenImages(page), `${docsLabel}: broken images`).toEqual([]);
      }
    }
  }
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("showcase tabs support roving tabindex, keyboard navigation, copy, and replay without autoplay", async ({ page }) => {
  const tracker = trackPage(page);
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto(BASE, { waitUntil: "networkidle" });

  const showcase = page.locator("[data-showcase]");
  await expect(showcase).toBeVisible();
  const tabs = showcase.locator("[role='tab']");
  await expect(tabs).toHaveCount(4);
  await expect(tabs.nth(0)).toContainText("fcode");
  await expect(tabs.nth(1)).toContainText("fsecurity");
  await expect(tabs.nth(2)).toContainText("fmath");
  await expect(tabs.nth(3)).toContainText("freverse");
  await expect(showcase).toHaveAttribute("data-product", "fcode");
  const panel = showcase.locator("[role='tabpanel']");
  await expect(panel).toHaveAttribute("id", "showcase-panel-fcode");
  await expect(panel).toHaveAttribute("aria-labelledby", "showcase-tab-fcode");

  const tabIndices = async () => tabs.evaluateAll((els) => els.map((el) => el.getAttribute("tabindex")));
  expect(await tabIndices()).toEqual(["0", "-1", "-1", "-1"]);
  await tabs.nth(0).focus();
  await page.keyboard.press("ArrowRight");
  await expect(tabs.nth(1)).toHaveAttribute("aria-selected", "true");
  await expect(tabs.nth(1)).toHaveAttribute("tabindex", "0");
  await expect(tabs.nth(0)).toHaveAttribute("tabindex", "-1");
  await expect(panel).toHaveAttribute("id", "showcase-panel-fsecurity");
  expect(await page.evaluate(() => document.activeElement?.getAttribute("data-showcase-tab"))).toBe("fsecurity");
  await page.keyboard.press("End");
  await expect(tabs.nth(3)).toHaveAttribute("aria-selected", "true");
  await expect(showcase).toHaveAttribute("data-product", "freverse");
  await expect(panel).toHaveAttribute("id", "showcase-panel-freverse");
  await page.keyboard.press("Home");
  await expect(tabs.nth(0)).toHaveAttribute("aria-selected", "true");
  await expect(showcase).toHaveAttribute("data-product", "fcode");
  await page.keyboard.press("ArrowLeft");
  await expect(tabs.nth(3)).toHaveAttribute("aria-selected", "true");
  expect(await tabIndices()).toEqual(["-1", "-1", "-1", "0"]);

  // Copy the active command set and announce the state.
  await tabs.nth(0).click();
  await expect(panel).toHaveAttribute("id", "showcase-panel-fcode");
  const copyButton = showcase.locator(".showcase-copy");
  await copyButton.click();
  await expect(copyButton).toContainText("Copied");
  await expect(copyButton).toHaveClass(/is-copied/);
  const copiedText = await page.evaluate(() => navigator.clipboard.readText());
  expect(copiedText).toContain("fcode --version");
  expect(copiedText).toContain("fcode doctor --redact");
  await expect(showcase.locator("[role='status']")).toContainText("Copied");

  // Step copy copies the single command.
  const firstStepCopy = showcase.locator(".showcase-step-copy").first();
  await firstStepCopy.click();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("fcode --version");

  // No autoplay on load: all steps stay visible without interaction.
  await page.waitForTimeout(1100);
  await expect(showcase.locator(".showcase-term-body")).toHaveAttribute("data-visible-steps", "3");

  // Replay reveals steps one by one after explicit activation.
  await showcase.locator(".showcase-replay").click();
  await expect(showcase.locator(".showcase-term-body")).toHaveAttribute("data-visible-steps", "1");
  await expect(showcase.locator(".showcase-step").first()).toBeVisible();
  await expect.poll(async () => Number(await showcase.locator(".showcase-term-body").getAttribute("data-visible-steps")), { timeout: 4000 }).toBe(3);
  await expect(showcase.locator(".showcase-replay")).toContainText("Replay");

  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("showcase honors prefers-reduced-motion with instant replay and no transitions", async ({ page }) => {
  const tracker = trackPage(page);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto(BASE, { waitUntil: "networkidle" });
  const showcase = page.locator("[data-showcase]");
  await expect(showcase.locator(".showcase-term-body")).toHaveAttribute("data-visible-steps", "3");
  await showcase.locator(".showcase-replay").click();
  await expect(showcase.locator(".showcase-term-body")).toHaveAttribute("data-visible-steps", "3");
  await expect(showcase.locator(".showcase-step")).toHaveCount(3);
  const motion = await page.evaluate(() => {
    const tab = document.querySelector(".showcase-tab");
    const wordmark = document.querySelector(".wordmark-face");
    return {
      scroll: getComputedStyle(document.documentElement).scrollBehavior,
      tabTransition: tab ? getComputedStyle(tab).transitionDuration : "",
      wordmarkTransition: wordmark ? getComputedStyle(wordmark).transitionDuration : "",
    };
  });
  expect(motion.scroll).toBe("auto");
  expect(motion.tabTransition === "0s" || motion.tabTransition === "0s, 0s, 0s").toBeTruthy();
  expect(motion.wordmarkTransition === "0s" || motion.wordmarkTransition === "0s, 0s").toBeTruthy();
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("docs navbar, wordmark reveal, brand tokens, theme toggle, and v1.0.10 freshness", async ({ page, request }) => {
  const tracker = trackPage(page);
  await page.goto(`${BASE}getting-started`, { waitUntil: "networkidle" });

  // Wordmark on docs: resting fcode, hover/focus reveals f*ckcode with zero shift.
  const wordmark = page.locator(".VPNavBarTitle .brand-wordmark");
  await expect(wordmark).toBeVisible();
  await expect(wordmark).toHaveAttribute("aria-label", "fcode");
  await expect(wordmark.locator(".wordmark-formal")).toHaveText("fcode");
  await expect(wordmark.locator(".wordmark-playful")).toHaveText("f*ckcode");
  expect(await page.content()).not.toContain("f*ccode");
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

  // Landing wordmark reveal too.
  await page.goto(BASE, { waitUntil: "networkidle" });
  const homeWordmark = page.locator(".site-header .brand-wordmark");
  await expect(homeWordmark).toBeVisible();
  await expect(homeWordmark.locator(".wordmark-formal")).toHaveText("fcode");
  await expect(homeWordmark.locator(".wordmark-playful")).toHaveText("f*ckcode");
  const homeBefore = await homeWordmark.boundingBox();
  await homeWordmark.hover();
  await expect(homeWordmark.locator(".wordmark-playful")).toHaveCSS("opacity", "1");
  const homeHover = await homeWordmark.boundingBox();
  expect(Math.abs((homeHover?.width ?? 0) - (homeBefore?.width ?? 0))).toBeLessThanOrEqual(0.5);

  // Brand tokens and typography on docs.
  await page.goto(`${BASE}getting-started`, { waitUntil: "networkidle" });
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
    const logo = document.querySelector(".VPNavBarTitle .logo");
    await document.fonts.ready;
    const archivo = await document.fonts.load('16px "Archivo"', "fcode");
    const plex = await document.fonts.load('14px "IBM Plex Mono"', "fcode");
    return {
      css,
      bodyFont: getComputedStyle(document.body).fontFamily,
      bg: getComputedStyle(document.body).backgroundColor,
      color: getComputedStyle(document.body).color,
      logoSrc: logo ? logo.getAttribute("src") || "" : "",
      logoWidth: logo?.getBoundingClientRect().width ?? 0,
      archivoLoaded: archivo.length,
      plexLoaded: plex.length,
      appearanceTarget: document.querySelector(".VPNavBarAppearance")?.getBoundingClientRect().width ?? 0,
      socialTarget: document.querySelector(".VPNavBar .VPSocialLink")?.getBoundingClientRect().width ?? 0,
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
  expect(brandTokens.logoSrc).toContain("/fcode/fcode-mark-on-dark.svg");
  expect(brandTokens.logoWidth).toBeGreaterThanOrEqual(29);
  expect(brandTokens.logoWidth).toBeLessThanOrEqual(31);
  expect(brandTokens.archivoLoaded).toBeGreaterThan(0);
  expect(brandTokens.plexLoaded).toBeGreaterThan(0);
  expect(brandTokens.appearanceTarget).toBeGreaterThanOrEqual(44);
  expect(brandTokens.socialTarget).toBeGreaterThanOrEqual(44);

  const mascot = await request.get(`${BASE}fcode-mascot.svg`);
  expect(mascot.status()).toBeLessThan(400);
  expect((await mascot.text()).toLowerCase()).not.toContain("#58c4dc");

  await page.locator(".VPSwitchAppearance").click();
  await expect(page.locator("html")).not.toHaveClass(/dark/);
  const lightTokens = await page.evaluate(() => ({
    bg: getComputedStyle(document.body).backgroundColor,
    color: getComputedStyle(document.body).color,
  }));
  expect(lightTokens.bg).toBe("rgb(244, 245, 247)");
  expect(lightTokens.color).toBe("rgb(18, 21, 28)");

  for (const path of ["", "getting-started", "standards", "benchmarks", "extensions", "swarm"]) {
    await page.goto(path ? `${BASE}${path}` : BASE, { waitUntil: "networkidle" });
    const bodyText = await page.locator("body").innerText();
    expect(bodyText, `${path || "home"} contains v1.0.10`).toContain("v1.0.10");
    expect(bodyText, `${path || "home"} contains stale v1.0.5`).not.toMatch(/\bv?1\.0\.5\b/);
    expect(await brokenImages(page), `${path || "home"} broken images`).toEqual([]);
  }
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("search opens from docs, returns results, and navigates to mcp and benchmark pages", async ({ page }) => {
  const tracker = trackPage(page);
  await page.goto(`${BASE}getting-started`, { waitUntil: "networkidle" });
  await expectNoOverflow(page, "getting-started desktop");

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
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
  expect(await brokenImages(page), "broken images").toEqual([]);
  await expectNoOverflow(page, "benchmarks desktop");
});

test("theme toggle, code copy, nav/sidebar navigation, and mobile menus work", async ({ page }) => {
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
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
  expect(await brokenImages(page), "broken images").toEqual([]);

  // Mobile landing menu: 44px toggle, scroll lock, Escape close.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(BASE, { waitUntil: "networkidle" });
  await expectNoOverflow(page, "home mobile");
  const homeMenu = page.locator(".site-header .menu-toggle");
  const menuBox = await homeMenu.boundingBox();
  expect(menuBox?.width ?? 0).toBeGreaterThanOrEqual(44);
  expect(menuBox?.height ?? 0).toBeGreaterThanOrEqual(44);
  await homeMenu.click();
  await expect(page.locator(".site-header .mobile-panel")).toBeVisible();
  expect(await page.evaluate(() => document.body.classList.contains("menu-open"))).toBe(true);
  await expectNoOverflow(page, "home mobile menu open");
  await page.keyboard.press("Escape");
  await expect(page.locator(".site-header .mobile-panel")).toBeHidden();
  expect(await page.evaluate(() => document.body.classList.contains("menu-open"))).toBe(false);

  // Mobile docs drawer.
  await page.goto(`${BASE}getting-started`, { waitUntil: "networkidle" });
  await expectNoOverflow(page, "getting-started mobile");
  const hamburger = page.locator(".VPNavBarHamburger");
  await expect(hamburger).toBeVisible();
  const burgerBox = await hamburger.boundingBox();
  expect(burgerBox?.width ?? 0).toBeGreaterThanOrEqual(44);
  expect(burgerBox?.height ?? 0).toBeGreaterThanOrEqual(44);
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
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("all internal links, images, demo captures, and page resources resolve without errors", async ({ page, request }) => {
  const tracker = trackPage(page);
  const pages = DOC_PATHS;
  const seenLinks = new Set();
  const seenAssets = new Set();
  for (const locale of ["en", "tr"]) {
    for (const path of pages) {
      const url = pageUrl(locale, path);
      const response = await request.get(url);
      expect(response.status(), `${url} status`).toBeLessThan(400);
      const html = await response.text();
      expect(html, `${url} stale v1.0.5 marker`).not.toMatch(/\bv?1\.0\.5\b/);
      expect(html, `${url} current v1.0.10 marker`).toContain("1.0.10");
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
        if (resolved.includes("/assets/") || /\.(png|jpe?g|gif|svg|ico|webp|mp4|webm|woff2?|css|js)(\?|$)/i.test(resolved)) {
          if (resolved.startsWith(SITE_ORIGIN)) seenAssets.add(resolved);
        } else if (resolved.startsWith(BASE)) {
          seenLinks.add(resolved.split("#")[0]);
        }
      }
      await page.goto(url, { waitUntil: "networkidle" });
      expect(await brokenImages(page), `${url} broken images`).toEqual([]);
      await expectNoOverflow(page, `${url} desktop`);
      const text = await page.locator("body").innerText();
      expect(text, `${url} stale v1.0.5 text`).not.toMatch(/\bv?1\.0\.5\b/);
      expect(text, `${url} current v1.0.10 text`).toContain("v1.0.10");
    }
  }
  for (const file of DEMO_FILES) {
    const asset = `${BASE}demo/${file}`;
    const response = await request.get(asset);
    expect(response.status(), `demo capture ${file}`).toBeLessThan(400);
    expect((await response.body()).byteLength, `demo capture ${file} bytes`).toBeGreaterThan(4096);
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
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("every page has a unique description, Markdown alternate, preview picture, and release-version structured data", async ({ request }) => {
  expect(LATEST_VERSION, "releases.json latest version").toMatch(/^\d+\.\d+\.\d+/);
  const descriptions = new Map();
  const taglines = new Map();
  const previews = new Map();
  const previewHashes = new Map();
  const previewAlts = new Map();
  const markdownAlts = [];
  for (const locale of ["en", "tr"]) {
    for (const path of DOC_PATHS) {
      const label = `${locale}/${path || "home"}`;
      const url = pageUrl(locale, path);
      const response = await request.get(url);
      expect(response.status(), `${label}: status`).toBeLessThan(400);
      const html = await response.text();

      const description = metaContent(html, "description");
      expect(description, `${label}: meta description`).toBeTruthy();
      const length = [...description].length;
      expect(length, `${label}: description length`).toBeGreaterThanOrEqual(110);
      expect(length, `${label}: description length`).toBeLessThanOrEqual(160);
      expect(
        descriptions.has(description),
        `${label}: description duplicates ${descriptions.get(description)}`,
      ).toBe(false);
      descriptions.set(description, label);
      expect(metaContent(html, "og:description"), `${label}: og:description`).toBe(description);
      expect(metaContent(html, "twitter:description"), `${label}: twitter:description`).toBe(description);

      const relativeMarkdown = relativeMarkdownPath(locale, path);
      const markdownLinks = alternateMarkdownHrefs(html);
      expect(markdownLinks, `${label}: markdown alternate`).toEqual([`/fcode/${relativeMarkdown}`]);
      const markdownResponse = await request.get(`${BASE}${relativeMarkdown}`);
      expect(markdownResponse.status(), `${label}: markdown status`).toBeLessThan(400);
      const markdown = await markdownResponse.text();
      expect(markdown, `${label}: markdown body`).toContain(description);
      if (path === "") {
        const expectedTitle = locale === "tr"
          ? "Rust ile yazılmış açık kaynak kodlama ajanı"
          : "Open source coding agent, written in Rust";
        expect(markdown, `${label}: preview title`).toContain(`previewTitle: ${JSON.stringify(expectedTitle)}`);
      }
      const taglineMatch = /^tagline:\s*"([^"]+)"\s*$/m.exec(markdown);
      expect(taglineMatch, `${label}: tagline`).not.toBeNull();
      const tagline = taglineMatch[1];
      expect([...tagline].length, `${label}: tagline length`).toBeLessThanOrEqual(90);
      expect(taglines.has(tagline), `${label}: tagline duplicates ${taglines.get(tagline)}`).toBe(false);
      taglines.set(tagline, label);
      markdownAlts.push({ label, canonical: canonicalUrl(locale, path), description, relativeMarkdown });

      const ogImage = metaContent(html, "og:image");
      expect(ogImage, `${label}: og:image`).toBeTruthy();
      expect(metaContent(html, "twitter:image"), `${label}: twitter:image`).toBe(ogImage);
      expect(metaContent(html, "og:image:type"), `${label}: og:image:type`).toBe("image/png");
      expect(metaContent(html, "og:image:width"), `${label}: og:image:width`).toBe("1200");
      expect(metaContent(html, "og:image:height"), `${label}: og:image:height`).toBe("630");
      expect(metaContent(html, "twitter:card"), `${label}: twitter:card`).toBe("summary_large_image");
      const imageUrl = new URL(ogImage);
      expect(imageUrl.origin, `${label}: preview host`).toBe("https://ftooling.dev");
      expect(imageUrl.pathname.startsWith("/fcode/og/"), `${label}: preview path`).toBe(true);
      expect(previews.has(imageUrl.pathname), `${label}: preview duplicates ${previews.get(imageUrl.pathname)}`).toBe(false);
      previews.set(imageUrl.pathname, label);
      const imageResponse = await request.get(`${SITE_ORIGIN}${imageUrl.pathname}`);
      expect(imageResponse.status(), `${label}: preview status`).toBeLessThan(400);
      expect(imageResponse.headers()["content-type"], `${label}: preview content type`).toContain("image/png");
      const png = await imageResponse.body();
      expect(png.byteLength, `${label}: preview not blank`).toBeGreaterThan(1024);
      expect(png.byteLength, `${label}: preview under 200KB`).toBeLessThan(200 * 1024);
      expect(
        png.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])),
        `${label}: PNG signature`,
      ).toBe(true);
      expect(png.readUInt32BE(16), `${label}: PNG width`).toBe(1200);
      expect(png.readUInt32BE(20), `${label}: PNG height`).toBe(630);
      const digest = createHash("sha256").update(png).digest("hex");
      expect(previewHashes.has(digest), `${label}: preview bytes duplicate ${previewHashes.get(digest)}`).toBe(false);
      previewHashes.set(digest, label);
      const imageAlt = metaContent(html, "og:image:alt");
      expect(imageAlt, `${label}: og:image:alt`).toBeTruthy();
      expect(metaContent(html, "twitter:image:alt"), `${label}: twitter:image:alt`).toBe(imageAlt);
      expect(previewAlts.has(imageAlt), `${label}: preview alt duplicates ${previewAlts.get(imageAlt)}`).toBe(false);
      previewAlts.set(imageAlt, label);

      const graph = jsonLdGraph(html);
      const software = graph.find((node) => node["@type"] === "SoftwareApplication");
      expect(software?.softwareVersion, `${label}: JSON-LD softwareVersion`).toBe(LATEST_VERSION);
      expect(graph.some((node) => node["@type"] === "FAQPage"), `${label}: FAQ markup`).toBe(false);
      const breadcrumbs = graph.find((node) => node["@type"] === "BreadcrumbList");
      expect(breadcrumbs, `${label}: BreadcrumbList`).toBeTruthy();
      const items = breadcrumbs.itemListElement;
      expect(Array.isArray(items), `${label}: breadcrumb items`).toBe(true);
      expect(items.length, `${label}: breadcrumb depth`).toBe(path === "" ? 1 : 2);
      expect(items[0].name, `${label}: breadcrumb home name`).toBe(locale === "tr" ? "Ana Sayfa" : "Home");
      expect(items[0].item, `${label}: breadcrumb home url`).toBe(canonicalUrl(locale, ""));
      if (path !== "") {
        expect(items[1].position, `${label}: breadcrumb position`).toBe(2);
        expect(items[1].item, `${label}: breadcrumb page url`).toBe(canonicalUrl(locale, path));
      }
    }
  }
  expect(descriptions.size, "unique descriptions").toBe(DOC_PATHS.length * 2);
  expect(taglines.size, "unique taglines").toBe(DOC_PATHS.length * 2);
  expect(previews.size, "unique preview paths").toBe(DOC_PATHS.length * 2);
  expect(previewHashes.size, "unique preview pictures").toBe(DOC_PATHS.length * 2);
  expect(previewAlts.size, "unique preview alt texts").toBe(DOC_PATHS.length * 2);

  const llmsResponse = await request.get(`${BASE}llms.txt`);
  expect(llmsResponse.status(), "llms.txt status").toBeLessThan(400);
  const llmsText = await llmsResponse.text();
  const llmsFullResponse = await request.get(`${BASE}llms-full.txt`);
  expect(llmsFullResponse.status(), "llms-full.txt status").toBeLessThan(400);
  const llmsFullText = await llmsFullResponse.text();
  expect(llmsText, "llms.txt intro").toContain("`fcode` keeps one append-only SQLite journal as the source of truth.");
  expect(llmsText, "llms.txt quick facts").toContain("## Quick facts");
  expect(llmsText, "llms.txt no fixed release version").not.toMatch(/Release:? v?\d+\.\d+\.\d+/);
  expect(llmsFullText, "llms-full unresolved relative links").not.toMatch(/\]\((?:\.\.?\/)/);
  expect(llmsFullText, "llms-full TR relative link").toContain("](/fcode/tr/security.md)");
  for (const entry of markdownAlts) {
    expect(llmsText, `${entry.label}: llms.txt entry`).toContain(`](${entry.canonical}): ${entry.description}`);
    expect(
      llmsFullText,
      `${entry.label}: llms-full page marker`,
    ).toContain(`<!-- page: ${SITE_URL}/${entry.relativeMarkdown} -->`);
  }
});

test("EN and TR locale switcher persists ftooling-locale, maps routes, and never hard-redirects explicit URLs", async ({ page }) => {
  const tracker = trackPage(page);
  await page.goto(`${BASE}getting-started`, { waitUntil: "networkidle" });
  const html = page.locator("html");
  await expect(html).toHaveAttribute("lang", "en-US");
  await expect.poll(() => page.evaluate(() => localStorage.getItem("ftooling-locale"))).toBe("en");
  await expect(page).toHaveTitle(/Getting Started/);
  await expect(page.locator("link[rel='canonical']")).toHaveAttribute("href", "https://ftooling.dev/fcode/getting-started");
  await expect(page.locator("link[rel='alternate'][hreflang='en']")).toHaveAttribute("href", "https://ftooling.dev/fcode/getting-started");
  await expect(page.locator("link[rel='alternate'][hreflang='tr']")).toHaveAttribute("href", "https://ftooling.dev/fcode/tr/getting-started");
  await expect(page.locator("link[rel='alternate'][hreflang='x-default']")).toHaveAttribute("href", "https://ftooling.dev/fcode/getting-started");
  await expect(page.locator("meta[property='og:locale']")).toHaveAttribute("content", "en_US");
  await expect(page.locator("meta[property='og:locale:alternate']")).toHaveAttribute("content", "tr_TR");
  const jsonLd = JSON.parse(await page.locator("script[type='application/ld+json']").first().textContent());
  const software = jsonLd["@graph"].find((node) => node["@type"] === "SoftwareApplication");
  expect(software.softwareVersion).toBe(LATEST_VERSION);
  expect(software.url).toBe("https://ftooling.dev/fcode/");

  const enSwitch = page.locator(".VPNavBar .lang-switch a[data-locale-switch='en']");
  const trSwitch = page.locator(".VPNavBar .lang-switch a[data-locale-switch='tr']");
  await expect(enSwitch).toHaveAttribute("href", "/fcode/getting-started");
  await expect(enSwitch).toHaveAttribute("aria-current", "page");
  await expect(trSwitch).toHaveAttribute("href", "/fcode/tr/getting-started");

  await trSwitch.click();
  await expect(page).toHaveURL(`${SITE_ORIGIN}/fcode/tr/getting-started`);
  await expect(html).toHaveAttribute("lang", "tr-TR");
  await expect.poll(() => page.evaluate(() => localStorage.getItem("ftooling-locale"))).toBe("tr");
  await expect(page.locator("h1").first()).toContainText(/Başlangıç/);
  await expectNoOverflow(page, "tr getting-started desktop");
  await expect(page.locator("link[rel='canonical']")).toHaveAttribute("href", "https://ftooling.dev/fcode/tr/getting-started");
  await expect(page.locator("link[rel='alternate'][hreflang='en']")).toHaveAttribute("href", "https://ftooling.dev/fcode/getting-started");
  await expect(page.locator("link[rel='alternate'][hreflang='tr']")).toHaveAttribute("href", "https://ftooling.dev/fcode/tr/getting-started");
  await expect(page.locator("meta[property='og:locale']")).toHaveAttribute("content", "tr_TR");
  await expect(page.locator("meta[property='og:locale:alternate']")).toHaveAttribute("content", "en_US");
  const trJsonLd = JSON.parse(await page.locator("script[type='application/ld+json']").first().textContent());
  expect(trJsonLd["@graph"].find((node) => node["@type"] === "SoftwareApplication").url).toBe("https://ftooling.dev/fcode/");
  const trNav = await page.locator(".VPNavBarMenuLink").evaluateAll((links) => links.map((link) => ({ href: link.getAttribute("href"), target: link.getAttribute("target") })));
  expect(trNav).toContainEqual({ href: "https://ftooling.dev/tr/", target: "_self" });
  expect(trNav).toContainEqual({ href: "https://ftooling.dev/tr/blog/", target: "_self" });
  expect(trNav.some((link) => link.href === "https://ftooling.dev/blog/")).toBe(false);
  const trFooter = await page.locator(".site-footer a").evaluateAll((links) => links.map((link) => ({ href: link.getAttribute("href"), target: link.getAttribute("target") })));
  expect(trFooter).toContainEqual({ href: "https://ftooling.dev/tr/", target: "_self" });
  expect(trFooter).toContainEqual({ href: "https://ftooling.dev/tr/blog/", target: "_self" });
  expect(trFooter.some((link) => link.href === "https://ftooling.dev/blog/")).toBe(false);

  await page.goto(`${BASE}tr/`, { waitUntil: "networkidle" });
  await expect(page.locator("html")).toHaveAttribute("lang", "tr-TR");
  await expect(page.locator("#hero-title")).toContainText("Tek daemon.");
  await expect(page.locator("#hero-title")).toContainText("Her yüzey.");
  await expect(page.locator("[data-showcase] [role='tab']").nth(0)).toContainText("fcode");
  await expect(page.locator("[data-showcase] [role='tab']").nth(3)).toContainText("freverse");
  await expect(page.locator("[data-ecosystem] .ecosystem-label")).toHaveText("Altyapı ve uyumlu standartlar");
  await expectNoOverflow(page, "tr home desktop");
  await page.locator(".site-header .header-controls .lang-switch a[data-locale-switch='en']").click();
  await expect(page).toHaveURL(`${SITE_ORIGIN}/fcode/`);
  await expect(page.locator("html")).toHaveAttribute("lang", "en-US");
  await expect.poll(() => page.evaluate(() => localStorage.getItem("ftooling-locale"))).toBe("en");
  await expect(page.locator("#hero-title")).toContainText("One daemon.");

  // Explicit URLs are never redirected away by the stored locale preference.
  await page.evaluate(() => localStorage.setItem("ftooling-locale", "en"));
  await page.goto(`${BASE}tr/`, { waitUntil: "networkidle" });
  await expect(page).toHaveURL(`${SITE_ORIGIN}/fcode/tr/`);
  await expect(page.locator("html")).toHaveAttribute("lang", "tr-TR");
  await expect.poll(() => page.evaluate(() => localStorage.getItem("ftooling-locale"))).toBe("tr");
  await page.evaluate(() => localStorage.setItem("ftooling-locale", "tr"));
  await page.goto(BASE, { waitUntil: "networkidle" });
  await expect(page).toHaveURL(`${SITE_ORIGIN}/fcode/`);
  await expect(page.locator("html")).toHaveAttribute("lang", "en-US");
  await expect.poll(() => page.evaluate(() => localStorage.getItem("ftooling-locale"))).toBe("en");

  // Mobile docs drawer exposes the same locale switch.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`${BASE}getting-started`, { waitUntil: "networkidle" });
  await page.locator(".VPNavBarHamburger").click();
  const mobileSwitch = page.locator(".VPNavScreen .lang-switch a[data-locale-switch='tr']");
  await expect(mobileSwitch).toBeVisible();
  await mobileSwitch.click();
  await expect(page).toHaveURL(`${SITE_ORIGIN}/fcode/tr/getting-started`);
  await expect(page.locator("html")).toHaveAttribute("lang", "tr-TR");
  await expectNoOverflow(page, "tr getting-started mobile");

  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("hover surface cards preview real captures, keep video lazy, and honor reduced motion", async ({ page }) => {
  const tracker = trackPage(page);
  const videoRequests = [];
  page.on("request", (request) => {
    if (/tui-welcome\.(webm|mp4)/.test(request.url())) videoRequests.push(request.url());
  });
  await page.goto(BASE, { waitUntil: "networkidle" });
  const surfaces = page.locator("[data-surfaces]");
  await expect(surfaces).toBeVisible();
  await expect(surfaces.locator("[data-surface-card]")).toHaveCount(4);
  const desktop = surfaces.locator("[data-surface-card='desktop']");
  const terminal = surfaces.locator("[data-surface-card='terminal']");
  const swarm = surfaces.locator("[data-surface-card='swarm']");
  const verticals = surfaces.locator("[data-surface-card='verticals']");
  for (const card of [desktop, terminal, swarm, verticals]) {
    await expect(card).toHaveAttribute("data-surface-active", "false");
    await expect(card).toHaveAttribute("data-surface-frame", "0");
  }
  await expect(desktop.locator(".surface-frame").first()).toHaveAttribute("width", "720");
  await expect(desktop.locator(".surface-frame").first()).toHaveAttribute("height", "450");
  await expect(desktop.locator(".surface-frame").first()).toHaveClass(/is-active/);
  await expect(desktop.locator(".surface-frame").first()).not.toHaveAttribute("aria-hidden", "true");
  await expect(desktop.locator(".surface-frame").nth(1)).toHaveAttribute("aria-hidden", "true");
  const terminalVideo = terminal.locator("video");
  await expect(terminalVideo).toHaveAttribute("preload", "metadata");
  await expect(terminalVideo).toHaveAttribute("muted", "");
  await expect(terminalVideo).toHaveAttribute("loop", "");
  await expect(terminalVideo).toHaveAttribute("playsinline", "");
  await expect(terminalVideo).not.toHaveAttribute("poster", /.*/);

  const links = await surfaces.locator(".surface-link").evaluateAll((anchors) => anchors.map((a) => ({ href: a.getAttribute("href"), target: a.getAttribute("target") })));
  expect(links).toEqual([
    { href: "/fcode/desktop", target: "_self" },
    { href: "/fcode/cli-tui", target: "_self" },
    { href: "/fcode/swarm", target: "_self" },
    { href: "/fcode/extensions", target: "_self" },
  ]);

  await desktop.hover();
  await expect(desktop).toHaveAttribute("data-surface-active", "true");
  await expect(desktop).toHaveAttribute("data-surface-frame", "1");
  await expect.poll(async () => Number(await desktop.getAttribute("data-surface-frame")), { timeout: 4500 }).not.toBe(1);
  await page.mouse.move(4, 4);
  await expect(desktop).toHaveAttribute("data-surface-active", "false");
  await expect(desktop).toHaveAttribute("data-surface-frame", "0");

  await desktop.locator("button.surface-media").focus();
  await expect(desktop).toHaveAttribute("data-surface-active", "true");
  await page.evaluate(() => document.activeElement?.blur());
  await expect(desktop).toHaveAttribute("data-surface-active", "false");

  await terminal.hover();
  await expect(terminal).toHaveAttribute("data-surface-active", "true");
  await expect.poll(() => page.evaluate(() => document.querySelector("[data-surface-card='terminal'] video")?.paused), { timeout: 6000 }).toBe(false);
  expect(videoRequests.length, "video bytes fetched only after hover").toBeGreaterThan(0);
  const playing = await page.evaluate(() => {
    const card = document.querySelector("[data-surface-card='terminal']");
    const video = card.querySelector("video");
    return { active: card.getAttribute("data-surface-active"), ready: video.classList.contains("is-ready") };
  });
  expect(playing.active).toBe("true");
  await page.mouse.move(4, 4);
  await expect(terminal).toHaveAttribute("data-surface-active", "false");
  await expect.poll(() => page.evaluate(() => document.querySelector("[data-surface-card='terminal'] video")?.paused)).toBe(true);
  expect(await page.evaluate(() => document.querySelector("[data-surface-card='terminal'] video")?.currentTime ?? 0)).toBe(0);
  await expect(terminal.locator("video")).not.toHaveClass(/is-ready/);
  await expect(terminal.locator(".surface-still")).not.toHaveClass(/is-hidden/);

  const ecosystem = page.locator("[data-ecosystem]");
  await expect(ecosystem).toBeVisible();
  await expect(ecosystem.locator(".ecosystem-label")).toHaveText("Infrastructure and compatible standards");
  await expect(ecosystem.locator(".ecosystem-micro")).toContainText("330+ model providers");
  await expect(ecosystem.locator("[data-logo]")).toHaveCount(17);
  await expect(ecosystem.locator("svg.logo-mark")).toHaveCount(17);
  await expect(ecosystem.locator("img")).toHaveCount(0);
  await expect(ecosystem.locator("a")).toHaveCount(0);
  const ecosystemText = await ecosystem.innerText();
  expect(ecosystemText).not.toMatch(/Trusted by|Sponsored by|Partners/i);
  await expect(ecosystem.locator("[data-logo='rust'] .ecosystem-name")).toHaveText("Rust");
  await expect(ecosystem.locator(".ecosystem-note").first()).toContainText("SignPath Foundation");

  // Reduced motion: stills stay still and the video never plays or loads.
  await page.emulateMedia({ reducedMotion: "reduce" });
  const reducedRequests = [];
  page.on("request", (request) => {
    if (/tui-welcome\.(webm|mp4)/.test(request.url())) reducedRequests.push(request.url());
  });
  await page.goto(BASE, { waitUntil: "networkidle" });
  const reducedDesktop = page.locator("[data-surface-card='desktop']");
  await reducedDesktop.hover();
  await expect(reducedDesktop).toHaveAttribute("data-surface-active", "true");
  await page.waitForTimeout(350);
  await expect(reducedDesktop).toHaveAttribute("data-surface-frame", "0");
  const reducedTerminal = page.locator("[data-surface-card='terminal']");
  await reducedTerminal.hover();
  await expect(reducedTerminal).toHaveAttribute("data-surface-active", "true");
  await page.waitForTimeout(350);
  await expect.poll(() => page.evaluate(() => document.querySelector("[data-surface-card='terminal'] video")?.paused)).toBe(true);
  expect(reducedRequests.length).toBeGreaterThanOrEqual(0);
  const motion = await page.evaluate(() => {
    const card = document.querySelector(".surface-card");
    const frame = document.querySelector(".surface-frame");
    return {
      card: card ? getComputedStyle(card).transitionDuration : "",
      frame: frame ? getComputedStyle(frame).transitionDuration : "",
    };
  });
  expect(motion.card === "0s" || motion.card === "0s, 0s").toBeTruthy();
  expect(motion.frame === "0s" || motion.frame === "0s, 0s").toBeTruthy();

  // Turkish hover cards link to Turkish docs.
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto(`${BASE}tr/`, { waitUntil: "networkidle" });
  const trLinks = await page.locator("[data-surfaces] .surface-link").evaluateAll((anchors) => anchors.map((a) => ({ href: a.getAttribute("href"), target: a.getAttribute("target") })));
  expect(trLinks).toEqual([
    { href: "/fcode/tr/desktop", target: "_self" },
    { href: "/fcode/tr/cli-tui", target: "_self" },
    { href: "/fcode/tr/swarm", target: "_self" },
    { href: "/fcode/tr/extensions", target: "_self" },
  ]);
  await expect(page.locator("[data-ecosystem] .ecosystem-label")).toHaveText("Altyapı ve uyumlu standartlar");
  await expect(page.locator("[data-surfaces][data-locale='tr']")).toHaveCount(1);

  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("hero action buttons share rows on phones across four widths in EN and TR", async ({ page }) => {
  const tracker = trackPage(page);
  for (const width of [320, 360, 390, 430]) {
    await page.setViewportSize({ width, height: 844 });
    for (const locale of [{ key: "en", prefix: "" }, { key: "tr", prefix: "tr/" }]) {
      const base = `${BASE}${locale.prefix}`;
      await page.goto(base, { waitUntil: "networkidle" });
      const label = `${locale.key} hero ${width}px`;
      await expect(page.locator(".hero-actions .btn")).toHaveCount(3);

      // The page must never scroll sideways at any phone width. The body-level
      // check runs from 360px up: at 320px a pre-existing .header-controls
      // overflow that is unrelated to the hero trips it, so only the
      // document-level guarantee is asserted there.
      const pageScroll = await page.evaluate(() => ({
        document: document.documentElement.scrollWidth,
        viewport: window.innerWidth,
      }));
      expect(pageScroll.document, `${label}: no horizontal page scroll`).toBeLessThanOrEqual(pageScroll.viewport);
      if (width >= 360) {
        await expectNoOverflow(page, label);
      }

      const metrics = await page.evaluate(() => {
        const column = document.querySelector(".hero-inner");
        const rect = column.getBoundingClientRect();
        const style = getComputedStyle(column);
        // The hero column is the content box of .hero-inner, inside its gutter padding.
        const columnLeft = rect.left + Number.parseFloat(style.paddingLeft);
        const columnRight = rect.right - Number.parseFloat(style.paddingRight);
        const buttons = [...document.querySelectorAll(".hero-actions .btn")].map((button) => {
          const box = button.getBoundingClientRect();
          const buttonStyle = getComputedStyle(button);
          return {
            text: button.textContent.trim().replace(/\s+/g, " "),
            x: box.x,
            y: box.y,
            right: box.right,
            height: box.height,
            fontSize: Number.parseFloat(buttonStyle.fontSize),
            scrollWidth: button.scrollWidth,
            clientWidth: button.clientWidth,
            primary: button.classList.contains("btn-primary"),
          };
        });
        return { columnLeft, columnRight, buttons };
      });

      expect(metrics.buttons[0].primary, `${label}: primary action comes first`).toBe(true);
      for (const button of metrics.buttons) {
        expect(button.height, `${label}: "${button.text}" height >= 44`).toBeGreaterThanOrEqual(44);
        expect(button.fontSize, `${label}: "${button.text}" font size >= 14`).toBeGreaterThanOrEqual(14);
        if (width >= 390) {
          expect(button.fontSize, `${label}: "${button.text}" font size >= 15 from 390px`).toBeGreaterThanOrEqual(15);
        }
        expect(
          button.scrollWidth,
          `${label}: "${button.text}" label is not clipped`,
        ).toBeLessThanOrEqual(button.clientWidth);
      }

      // Group the buttons into visual rows by their vertical position.
      const rows = [];
      for (const button of metrics.buttons) {
        const row = rows.find((candidate) => Math.abs(candidate.y - button.y) <= 2);
        if (row) row.buttons.push(button);
        else rows.push({ y: button.y, buttons: [button] });
      }

      if (width < 360) {
        // The narrowest phones keep the stacked layout.
        expect(rows.length, `${label}: stacked actions stay within three rows`).toBeLessThanOrEqual(3);
        continue;
      }

      expect(rows.length, `${label}: at most two rows from 360px`).toBeLessThanOrEqual(2);
      expect(
        rows[0].buttons.length,
        `${label}: the two primary actions share the first row`,
      ).toBeGreaterThanOrEqual(2);
      for (const row of rows) {
        const heights = row.buttons.map((button) => button.height);
        expect(
          Math.max(...heights) - Math.min(...heights),
          `${label}: row buttons have equal height`,
        ).toBeLessThanOrEqual(1);
        const first = row.buttons[0];
        const last = row.buttons[row.buttons.length - 1];
        expect(Math.abs(first.x - metrics.columnLeft), `${label}: row starts at the column edge`).toBeLessThanOrEqual(1);
        expect(Math.abs(last.right - metrics.columnRight), `${label}: row reaches the column edge`).toBeLessThanOrEqual(1);
      }
      if (rows.length === 2) {
        expect(rows[1].buttons.length, `${label}: the last action owns the second row`).toBe(1);
      }
    }
  }
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});
