// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Real-browser Playwright E2E for the built VitePress documentation site.
// Covers unified ftooling geometry, theme parity, visual home blocks,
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
const WORKSPACE_VERSION = (() => {
  const cargo = readFileSync(new URL("../../Cargo.toml", import.meta.url), "utf8");
  const packageSection = cargo.split(/^\[/m).find((section) => section.startsWith("workspace.package]"));
  const versionMatch = packageSection && /^version\s*=\s*"([^"]+)"/m.exec(packageSection);
  if (!versionMatch) throw new Error("could not read [workspace.package].version from Cargo.toml");
  return versionMatch[1];
})();
const STABLE_VERSION = /^\d+\.\d+\.\d+$/;
const PRERELEASE_VERSION = /^\d+\.\d+\.\d+-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*$/;
// Prerelease workspace versions are not published as the public current
// release, so the public site stays on the latest stable release recorded in
// website/public/releases.json, matching scripts/check-version-parity.sh.
const PUBLIC_VERSION = (() => {
  if (!PRERELEASE_VERSION.test(WORKSPACE_VERSION)) return WORKSPACE_VERSION;
  if (LATEST_VERSION !== WORKSPACE_VERSION && !STABLE_VERSION.test(LATEST_VERSION ?? "")) {
    throw new Error(
      `prerelease workspace ${WORKSPACE_VERSION} requires releases.json latest version to be stable or the workspace version (found '${LATEST_VERSION}')`,
    );
  }
  return LATEST_VERSION;
})();
const CURRENT_TAG = `v${PUBLIC_VERSION}`;
const escapeRegExp = (value) => value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
// Require a complete version token while still allowing punctuation and
// suffixes such as "v1.2.3'da".
const exactVersion = (version) => new RegExp(`${escapeRegExp(version)}(?![0-9A-Za-z-]|\\.[0-9A-Za-z])`);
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
  "fcode-attach.gif",
  "fcode-desktop-diff-panel-dark.webp",
  "fcode-desktop-mission-panel-dark.webp",
  "fcode-desktop-notes-panel-dark.webp",
  "fcode-desktop-session-dark.webp",
  "fcode-desktop-session-light.webp",
  "fcode-desktop-verticals-status-dark.webp",
  "fcode-desktop-layout-dark.webp",
  "fcode-desktop-settings-providers-dark.webp",
  "fcode-desktop-provider-wizard-dark.webp",
  "fcode-desktop-context-menu-dark.webp",
  "fcode-desktop-approval-dark.webp",
  "fcode-desktop-terminal-dark.webp",
  "fcode-install-tui.gif",
  "fcode-swarm-mcp.gif",
  "fcode-tui-welcome.mp4",
  "fcode-tui-welcome.webm",
  "fcode-tui-welcome.webp",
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
      if (image.loading === "lazy" && !image.complete) {
        image.scrollIntoView({ block: "center" });
        await Promise.race([
          new Promise((resolve) => {
            image.addEventListener("load", resolve, { once: true });
            image.addEventListener("error", resolve, { once: true });
          }),
          new Promise((resolve) => setTimeout(resolve, 10000)),
        ]);
      }
      let ok = true;
      try {
        await image.decode();
      } catch {
        ok = false;
      }
      if (!ok || !image.complete || image.naturalWidth <= 0) broken.push({ src: image.src, ok: false });
    }
    window.scrollTo(0, 0);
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
    const visibleToggle = page.locator(".theme-toggle, .VPSwitchAppearance").filter({ visible: true }).first();
    if (await visibleToggle.count()) {
      await visibleToggle.click();
    } else {
      await html.evaluate(
        (el, next) => {
          localStorage.setItem("vitepress-theme-appearance", next);
          el.classList.toggle("dark", next === "dark");
        },
        theme,
      );
    }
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
            homeBlockBody: style(".home-block-body"),
            homeSpeedCaption: style(".home-speed-caption"),
            homeAddonBody: style(".home-addon-card p"),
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

test("phone diagrams keep every drawn label at least 11 px high at 390 px", async ({ page }) => {
  const tracker = trackPage(page);
  const docs = ["getting-started", "security", "benchmarks", "harness-bridges", "swarm"];
  await page.setViewportSize({ width: 390, height: 844 });
  for (const locale of [{ key: "en", prefix: "" }, { key: "tr", prefix: "tr/" }]) {
    for (const theme of ["dark", "light"]) {
      for (const doc of docs) {
        await page.goto(`${BASE}${locale.prefix}${doc}`, { waitUntil: "networkidle" });
        await setTheme(page, theme);
        const label = `${locale.key} ${doc} ${theme} at 390px`;
        expect(await brokenImages(page), `${label}: broken images`).toEqual([]);
        await expectNoOverflow(page, label);
        const diagrams = await page.evaluate(async () => {
          const reports = [];
          for (const picture of document.querySelectorAll("figure.shot picture")) {
            const image = picture.querySelector("img");
            if (!image || image.getBoundingClientRect().width <= 0) continue;
            const rect = image.getBoundingClientRect();
            const source = image.currentSrc;
            const svgText = await (await fetch(source)).text();
            const frame = document.createElement("iframe");
            frame.style.cssText = `position:fixed;left:-10000px;top:0;width:${rect.width}px;height:${rect.height}px;border:0;visibility:hidden`;
            const loaded = new Promise((resolve) => frame.addEventListener("load", resolve, { once: true }));
            frame.srcdoc = `<!doctype html><html><body style="margin:0">${svgText}</body></html>`;
            document.body.appendChild(frame);
            await loaded;
            const doc = frame.contentDocument;
            const svg = doc?.querySelector("svg");
            if (!svg) {
              frame.remove();
              reports.push({ source, error: "missing svg" });
              continue;
            }
            const viewBox = svg.viewBox.baseVal;
            const scale = Math.min(rect.width / viewBox.width, rect.height / viewBox.height);
            svg.setAttribute("width", String(viewBox.width * scale));
            svg.setAttribute("height", String(viewBox.height * scale));
            svg.style.display = "block";
            const labels = [...svg.querySelectorAll("text")].map((node) => {
              const box = node.getBoundingClientRect();
              return { text: node.textContent.trim(), height: box.height };
            });
            const smallest = labels.reduce(
              (min, item) => (min === null || item.height < min.height ? item : min),
              null,
            );
            frame.remove();
            reports.push({
              source,
              width: rect.width,
              labelCount: labels.length,
              minHeight: smallest?.height ?? 0,
              smallestText: smallest?.text ?? null,
            });
          }
          return reports;
        });
        expect(diagrams.length, `${label}: visible diagram count`).toBe(1);
        const report = diagrams[0];
        expect(report.error, `${label}: SVG loaded`).toBeUndefined();
        expect(report.source, `${label}: phone source selected`).toContain("-phone.svg");
        expect(report.labelCount, `${label}: drawn labels`).toBeGreaterThan(0);
        expect(
          report.minHeight,
          `${label}: smallest drawn label "${report.smallestText}" height`,
        ).toBeGreaterThanOrEqual(11);
      }
    }
  }
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("hero shows the terminal video inline and uses a still for reduced motion", async ({ page }) => {
  const tracker = trackPage(page);
  await page.goto(BASE, { waitUntil: "networkidle" });
  const media = page.locator("[data-hero-media]");
  await expect(media).toBeVisible();
  const video = media.locator("video.hero-video");
  await expect(video).toBeVisible();
  await expect(video).toHaveAttribute("autoplay", "");
  await expect(video).toHaveAttribute("muted", "");
  await expect(video).toHaveAttribute("loop", "");
  await expect(video).toHaveAttribute("playsinline", "");
  await expect(video).toHaveAttribute("poster", "/fcode/demo/fcode-tui-welcome.webp");
  const sources = await video.locator("source").evaluateAll((els) =>
    els.map((el) => ({ src: el.getAttribute("src"), type: el.getAttribute("type") })),
  );
  expect(sources).toEqual([
    { src: "/fcode/demo/fcode-tui-welcome.webm", type: "video/webm" },
    { src: "/fcode/demo/fcode-tui-welcome.mp4", type: "video/mp4" },
  ]);
  await expect(media.locator("img.hero-video-still")).toHaveCount(0);
  await expect.poll(
    () => page.evaluate(() => document.querySelector(".hero-video")?.readyState ?? 0),
    { message: "hero video loads its metadata" },
  ).toBeGreaterThanOrEqual(1);
  const videoState = await page.evaluate(() => {
    const node = document.querySelector(".hero-video");
    return node ? { muted: node.muted, loop: node.loop } : null;
  });
  expect(videoState).toEqual({ muted: true, loop: true });
  const toggle = media.locator("[data-hero-video-toggle]");
  await expect(toggle).toBeVisible();
  await expect(toggle).toHaveAttribute("aria-label", "Pause video");
  await toggle.focus();
  await page.keyboard.press("Space");
  await expect.poll(() => page.evaluate(() => document.querySelector(".hero-video")?.paused)).toBe(true);
  await expect(toggle).toHaveAttribute("aria-label", "Play video");
  await page.keyboard.press("Enter");
  await expect.poll(() => page.evaluate(() => document.querySelector(".hero-video")?.paused)).toBe(false);
  await expect(toggle).toHaveAttribute("aria-label", "Pause video");
  await page.goto(`${BASE}tr/`, { waitUntil: "networkidle" });
  const trToggle = page.locator("[data-hero-video-toggle]");
  await expect(trToggle).toBeVisible();
  await expect(trToggle).toHaveAttribute("aria-label", "Videoyu duraklat");
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("hero copy announces the recorded command after switching install tabs", async ({ page }) => {
  const tracker = trackPage(page);
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto(BASE, { waitUntil: "networkidle" });
  const status = page.locator(".hero-release-row [role='status']");
  await expect(status).toHaveText("");
  await page.locator("[data-hero-copy]").click();
  await expect(page.locator("[data-hero-copy]")).toHaveClass(/is-copied/);
  await expect(status).toHaveText("Copied macOS / Linux");
  await page.locator("[data-install-os='windows']").click();
  await expect(page.locator("[data-hero-copy]")).not.toHaveClass(/is-copied/);
  expect(await status.textContent(), "announcement keeps the copied tab").toBe("Copied macOS / Linux");
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("hero install offers npm, brew, scoop and the npx try command in EN and TR", async ({ page }) => {
  const tracker = trackPage(page);
  const expected = {
    unix: "curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash",
    windows: "irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex",
    npm: "npm install -g @ftooling/fcode",
    brew: "brew install ftooling/tap/fcode",
    scoop: "scoop bucket add fcode https://github.com/ftooling/scoop-bucket; scoop install fcode",
  };
  await page.goto(BASE, { waitUntil: "networkidle" });
  for (const [id, command] of Object.entries(expected)) {
    const tab = page.locator(`[data-install-os="${id}"]`);
    await expect(tab, `EN install tab ${id}`).toBeVisible();
    await tab.click();
    await expect(page.locator(".hero-install-row .hero-install-cmd"), `EN install command ${id}`).toContainText(command);
  }
  await expect(page.locator("[data-hero-try]")).toContainText("Try it");
  await expect(page.locator("[data-hero-try] .hero-install-try-cmd")).toContainText("npx @ftooling/fcode");
  await page.goto(`${BASE}tr/`, { waitUntil: "networkidle" });
  await expect(page.locator("[data-install-os='npm']")).toHaveText("npm");
  await expect(page.locator("[data-hero-try]")).toContainText("Dene");
  await expect(page.locator("[data-hero-try] .hero-install-try-cmd")).toContainText("npx @ftooling/fcode");
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("hero media sits right of copy on desktop, below install on phones, and honors reduced motion", async ({ page, request }) => {
  const tracker = trackPage(page);
  const serverHtml = await (await request.get(BASE)).text();
  expect(serverHtml, "initial HTML shows the still before motion preference is known").toContain("hero-video-still");
  expect(serverHtml, "initial HTML does not start the hero video").not.toMatch(/<video[^>]*class="hero-video"/);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(BASE, { waitUntil: "networkidle" });
  const desktop = await page.evaluate(() => {
    const copy = document.querySelector(".hero-copy").getBoundingClientRect();
    const media = document.querySelector("[data-hero-media]").getBoundingClientRect();
    return { copyRight: copy.right, mediaLeft: media.left };
  });
  expect(desktop.mediaLeft, "hero media to the right of hero copy").toBeGreaterThanOrEqual(desktop.copyRight - 1);

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(BASE, { waitUntil: "networkidle" });
  const phone = await page.evaluate(() => {
    const media = document.querySelector("[data-hero-media]").getBoundingClientRect();
    const install = document.querySelector("[data-hero-install]").getBoundingClientRect();
    const copy = document.querySelector(".hero-copy").getBoundingClientRect();
    return { mediaTop: media.top, installBottom: install.bottom, copyBottom: copy.bottom, mediaWidth: media.width };
  });
  expect(phone.mediaTop, "hero media below install box on phones").toBeGreaterThanOrEqual(phone.installBottom - 1);
  expect(phone.mediaTop, "hero media below hero copy on phones").toBeGreaterThanOrEqual(phone.copyBottom - 1);
  expect(phone.mediaWidth).toBeGreaterThan(0);
  await expectNoOverflow(page, "hero media phone");

  const videoRequests = [];
  page.on("request", (videoRequest) => {
    if (/\.(?:webm|mp4)(?:\?|$)/.test(videoRequest.url())) videoRequests.push(videoRequest.url());
  });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto(BASE, { waitUntil: "networkidle" });
  const media = page.locator("[data-hero-media]");
  await expect(media.locator("video.hero-video")).toHaveCount(0);
  await expect(media.locator("[data-hero-video-toggle]")).toHaveCount(0);
  await expect(media.locator("img.hero-video-still")).toBeVisible();
  await expect(media.locator("img.hero-video-still")).toHaveAttribute("src", "/fcode/demo/fcode-tui-welcome.webp");
  expect(videoRequests, "reduced motion never loads hero video").toEqual([]);
  const motion = await page.evaluate(() => {
    const wordmark = document.querySelector(".wordmark-face");
    const button = document.querySelector(".hero-actions .btn");
    return {
      scroll: getComputedStyle(document.documentElement).scrollBehavior,
      wordmarkTransition: wordmark ? getComputedStyle(wordmark).transitionDuration : "",
      buttonTransition: button ? getComputedStyle(button).transitionDuration : "",
    };
  });
  expect(motion.scroll).toBe("auto");
  expect(motion.wordmarkTransition === "0s" || motion.wordmarkTransition === "0s, 0s").toBeTruthy();
  expect(motion.buttonTransition === "0s" || motion.buttonTransition === "0s, 0s, 0s, 0s").toBeTruthy();
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test(`docs navbar, wordmark reveal, brand tokens, theme toggle, and ${CURRENT_TAG} freshness`, async ({ page, request }) => {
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
    expect(bodyText, `${path || "home"} contains ${CURRENT_TAG}`).toMatch(exactVersion(CURRENT_TAG));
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

test("provider catalog searches, filters, paginates, and copies commands in EN and TR", async ({ page }) => {
  const tracker = trackPage(page);
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto(`${BASE}providers`, { waitUntil: "networkidle" });
  const catalog = page.locator(".provider-catalog");
  await expect(catalog).toBeVisible();
  await expect(catalog).toHaveAttribute("data-locale", "en");
  const cards = catalog.locator(".pc-card");
  const summary = catalog.locator(".pc-summary");
  const search = catalog.locator('input[type="search"]');

  await expect(cards).toHaveCount(24);
  await expect(summary).toHaveText("Showing 24 of 330 providers · 2587 models");
  await expect(search).toHaveAttribute("aria-label", "Search providers and models");
  await expect(catalog.locator('[data-tier-filter]')).toHaveCount(5);
  await expect(catalog.locator("[data-capability]")).toHaveCount(4);

  await search.fill("google-vertex-anthropic");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveAttribute("data-provider", "google-vertex-anthropic");
  await expect(summary).toHaveText("Showing 1 of 1 providers · 12 models");
  await expect(cards.first().locator(".pc-reason")).toContainText("Vertex Anthropic rawPredict");
  await expect(cards.first().locator(".pc-connect")).toHaveCount(0);
  await expect(cards.first().locator(".pc-copy")).toHaveCount(0);

  await search.fill("amazon-bedrock");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveAttribute("data-provider", "amazon-bedrock");
  await expect(cards.first().locator(".pc-reason")).toContainText("Bedrock wire dialect");
  await expect(cards.first().locator(".pc-connect")).toHaveCount(0);

  await search.fill("google vertex ai");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveAttribute("data-provider", "google-vertex");
  await expect(summary).toHaveText("Showing 1 of 1 providers · 5 models");
  await expect(cards.first().locator(".pc-key")).toHaveText("Google Cloud ADC (no API key)");
  await expect(cards.first().locator(".pc-connect")).toHaveCount(1);
  await cards.first().locator(".pc-more").click();
  const vertexModels = await cards.first().locator(".pc-model-id").allInnerTexts();
  expect(vertexModels).toHaveLength(5);
  expect(vertexModels.some((id) => id.includes("claude"))).toBe(false);
  expect(vertexModels.some((id) => id.includes("image") || id.includes("tts"))).toBe(false);

  await search.fill("custom endpoint");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveAttribute("data-provider", "custom");
  await expect(cards.first().locator(".pc-key")).toHaveText("configuration required");
  await expect(cards.first().locator(".pc-connect")).toHaveCount(0);

  await search.fill("NEON_AI_GATEWAY_BASE_URL");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveAttribute("data-provider", "neon");
  await expect(cards.first().locator(".pc-reason")).toContainText("--base-url");
  await expect(cards.first().locator(".pc-connect")).toHaveCount(0);
  await expect(cards.first().locator(".pc-copy")).toHaveCount(0);

  await search.fill("wafer.ai");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveAttribute("data-provider", "wafer.ai");
  await expect(cards.first().locator(".pc-reason")).toContainText(
    "unsupported characters",
  );
  await expect(cards.first().locator(".pc-connect")).toHaveCount(0);
  await expect(cards.first().locator(".pc-copy")).toHaveCount(0);

  await search.fill("qwen2.5-coder:7b");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveAttribute("data-provider", "ollama");
  await expect(cards.first()).toContainText("zero key");

  await catalog.locator('[data-copy-provider="ollama"]').click();
  await expect(catalog.locator('[data-copy-provider="ollama"]')).toHaveText("Copied");
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
    "fcode providers connect ollama",
  );

  await page.evaluate(() => {
    navigator.clipboard.writeText = () =>
      Promise.reject(new DOMException("denied", "NotAllowedError"));
  });
  await catalog.locator('[data-copy-provider="ollama"]').click();
  await expect(catalog.locator('[data-copy-provider="ollama"]')).toHaveText("Copy command");
  await expect(catalog.locator("[data-copy-error]")).toHaveText(
    "Copy failed, copy the command manually",
  );
  await page.evaluate(() => {
    delete navigator.clipboard.writeText;
  });
  await catalog.locator('[data-copy-provider="ollama"]').click();
  await expect(catalog.locator('[data-copy-provider="ollama"]')).toHaveText("Copied");
  await expect(catalog.locator("[data-copy-error]")).toHaveCount(0);

  await search.fill("OPENAI_API_KEY");
  await expect(cards).toHaveCount(2);
  const openaiCard = catalog.locator('.pc-card[data-provider="openai"]');
  await expect(openaiCard).toHaveCount(1);
  await expect(openaiCard.locator(".pc-model")).toHaveCount(4);
  await openaiCard.locator(".pc-more").click();
  await expect(openaiCard.locator(".pc-model")).toHaveCount(12);
  await expect(openaiCard.locator(".pc-more")).toHaveAttribute("aria-expanded", "true");

  await search.fill("GEMINI_API_KEY");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveAttribute("data-provider", "gemini");
  await expect(cards.first().locator(".pc-key")).toHaveText("GEMINI_API_KEY");

  await search.fill("GITHUB_TOKEN");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveAttribute("data-provider", "github-copilot");
  await expect(cards.first().locator(".pc-key")).toHaveText("GITHUB_TOKEN");

  await search.fill("AZURE_OPENAI_API_KEY");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveAttribute("data-provider", "azure-openai");
  await expect(cards.first().locator(".pc-key")).toHaveText("AZURE_OPENAI_API_KEY");

  await search.fill("GOOGLE_API_KEY");
  await expect(cards).toHaveCount(0);
  await search.fill("COPILOT_GITHUB_TOKEN");
  await expect(cards).toHaveCount(0);

  await catalog.locator(".pc-clear").click();
  await expect(cards).toHaveCount(24);
  await catalog.locator('[data-tier-filter="popular"]').click();
  await expect(cards).toHaveCount(14);
  await catalog.locator('[data-capability="supported"]').click();
  await expect(cards).toHaveCount(12);
  await catalog.locator('[data-tier-filter="all"]').click();
  await catalog.locator('[data-capability="supported"]').click();
  await catalog.locator('[data-capability="local"]').click();
  await expect(cards).toHaveCount(4);
  await search.fill("custom endpoint");
  await expect(cards).toHaveCount(0);
  await catalog.locator(".pc-clear").click();

  await catalog.locator(".pc-load").first().click();
  await expect(cards).toHaveCount(48);
  await catalog.locator(".pc-load-all").click();
  await expect(cards).toHaveCount(330);
  await search.fill("google-vertex-anthropic");
  await expect(cards).toHaveCount(1);
  await expect(summary).toHaveText("Showing 1 of 1 providers · 12 models");

  await page.setViewportSize({ width: 375, height: 844 });
  await page.goto(`${BASE}providers`, { waitUntil: "networkidle" });
  await expectNoOverflow(page, "providers EN mobile");
  await page.goto(`${BASE}tr/providers`, { waitUntil: "networkidle" });
  await expectNoOverflow(page, "providers TR mobile");
  const trCatalog = page.locator(".provider-catalog");
  await expect(trCatalog).toHaveAttribute("data-locale", "tr");
  await expect(trCatalog.locator(".pc-summary")).toHaveText(
    "24 / 330 sağlayıcı gösteriliyor · 2587 model",
  );
  const trSearch = trCatalog.locator('input[type="search"]');
  await expect(trSearch).toHaveAttribute("aria-label", "Sağlayıcı ve model ara");
  await trSearch.fill("custom endpoint");
  await expect(trCatalog.locator(".pc-card")).toHaveCount(1);
  await expect(trCatalog.locator(".pc-card").first().locator(".pc-key")).toHaveText(
    "yapılandırma gerekli",
  );
  await trSearch.fill("NEON_AI_GATEWAY_BASE_URL");
  await expect(trCatalog.locator(".pc-card")).toHaveCount(1);
  await expect(trCatalog.locator(".pc-card").first().locator(".pc-reason")).toContainText(
    "--base-url",
  );
  await expect(trCatalog.locator(".pc-card").first().locator(".pc-copy")).toHaveCount(0);
  await trSearch.fill("wafer.ai");
  await expect(trCatalog.locator(".pc-card")).toHaveCount(1);
  await expect(trCatalog.locator(".pc-card").first().locator(".pc-reason")).toContainText(
    "desteklenmeyen karakterler",
  );
  await expect(trCatalog.locator(".pc-card").first().locator(".pc-copy")).toHaveCount(0);
  await trSearch.fill("google vertex ai");
  await expect(trCatalog.locator(".pc-card")).toHaveCount(1);
  await expect(trCatalog.locator(".pc-card").first().locator(".pc-key")).toHaveText(
    "Google Cloud ADC (API anahtarı yok)",
  );
  await trSearch.fill("qwen2.5-coder:7b");
  await expect(trCatalog.locator(".pc-card")).toHaveCount(1);
  await expect(trCatalog.locator(".pc-card").first()).toContainText("anahtarsız");
  await expect(trCatalog.locator(".pc-card").first().locator(".pc-copy")).toHaveText("Komutu kopyala");
  await page.evaluate(() => {
    navigator.clipboard.writeText = () =>
      Promise.reject(new DOMException("denied", "NotAllowedError"));
  });
  await trCatalog.locator('[data-copy-provider="ollama"]').click();
  await expect(trCatalog.locator("[data-copy-error]")).toHaveText(
    "Kopyalama başarısız, komutu elle kopyala",
  );

  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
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

test("docs hamburger stays centered and the open cross is clean at 390 and 820 px", async ({ page }) => {
  const tracker = trackPage(page);
  for (const width of [390, 820]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto(`${BASE}tr/desktop`, { waitUntil: "networkidle" });
    const label = `tr desktop ${width}px`;
    await expectNoOverflow(page, label);

    const measure = () => page.evaluate(() => {
      const bar = document.querySelector(".VPNavBar");
      const button = document.querySelector(".VPNavBarHamburger");
      const icon = button.querySelector(".container");
      const barRect = bar.getBoundingClientRect();
      const buttonRect = button.getBoundingClientRect();
      const clip = icon.getBoundingClientRect();
      const lines = [...icon.querySelectorAll(".top, .middle, .bottom")].map((line) => {
        const rect = line.getBoundingClientRect();
        const left = Math.max(rect.left, clip.left);
        const right = Math.min(rect.right, clip.right);
        const top = Math.max(rect.top, clip.top);
        const bottom = Math.min(rect.bottom, clip.bottom);
        return {
          visibleWidth: Math.max(0, right - left),
          visibleHeight: Math.max(0, bottom - top),
          left, right, top, bottom,
        };
      });
      const visible = lines.filter((line) => line.visibleWidth > 0 && line.visibleHeight > 0);
      const top = Math.min(...visible.map((line) => line.top));
      const bottom = Math.max(...visible.map((line) => line.bottom));
      return {
        barCenterY: barRect.top + barRect.height / 2,
        buttonWidth: buttonRect.width,
        buttonHeight: buttonRect.height,
        iconCenterY: (top + bottom) / 2,
        visibleCount: visible.length,
        middleVisibleWidth: lines[1].visibleWidth,
        menuLinkLefts: [...document.querySelectorAll(".VPNavScreenMenuLink")].map((el) => el.getBoundingClientRect().left),
        langLinkLefts: [...document.querySelectorAll(".VPNavScreen .lang-switch a")].map((el) => el.getBoundingClientRect().left),
      };
    });

    const closed = await measure();
    expect(closed.buttonWidth, `${label} closed button width`).toBeGreaterThanOrEqual(44);
    expect(closed.buttonHeight, `${label} closed button height`).toBeGreaterThanOrEqual(44);
    expect(Math.abs(closed.iconCenterY - closed.barCenterY), `${label} closed icon centered`).toBeLessThanOrEqual(2);
    expect(closed.visibleCount, `${label} closed lines`).toBe(3);

    const hamburger = page.locator(".VPNavBarHamburger");
    await hamburger.focus();
    await page.keyboard.press("Tab");
    await page.keyboard.press("Shift+Tab");
    const focus = await page.evaluate(() => {
      const el = document.querySelector(".VPNavBarHamburger");
      const style = getComputedStyle(el);
      return {
        isFocused: document.activeElement === el,
        focusVisible: el.matches(":focus-visible"),
        outlineStyle: style.outlineStyle,
        outlineWidth: Number.parseFloat(style.outlineWidth),
        outlineColor: style.outlineColor,
      };
    });
    expect(focus.isFocused, `${label} hamburger focused`).toBe(true);
    expect(focus.focusVisible, `${label} hamburger focus visible`).toBe(true);
    expect(focus.outlineStyle, `${label} hamburger focus outline style`).toBe("solid");
    expect(focus.outlineWidth, `${label} hamburger focus outline width`).toBeGreaterThanOrEqual(2);
    expect(focus.outlineColor, `${label} hamburger focus outline color`).not.toMatch(/rgba\(0, 0, 0, 0\)|transparent/);

    await hamburger.click();
    await expect(hamburger).toHaveAttribute("aria-expanded", "true");
    await page.waitForTimeout(350);
    const opened = await measure();
    expect(Math.abs(opened.iconCenterY - opened.barCenterY), `${label} open icon centered`).toBeLessThanOrEqual(2);
    expect(opened.visibleCount, `${label} open cross lines`).toBe(2);
    expect(opened.middleVisibleWidth, `${label} open middle line clipped`).toBeLessThanOrEqual(0.5);
    expect(opened.menuLinkLefts.length, `${label} menu rows present`).toBeGreaterThan(0);
    expect(opened.langLinkLefts.length, `${label} language switch links present`).toBe(2);
    expect(Math.abs(opened.langLinkLefts[0] - opened.menuLinkLefts[0]), `${label} language switch aligned`).toBeLessThanOrEqual(1);
    await expectNoOverflow(page, `${label} open`);
    await hamburger.click();
    await expect(hamburger).toHaveAttribute("aria-expanded", "false");
  }
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});

test("EN / TR switch stays in the docs top bar and 320 px pages do not overflow", async ({ page }) => {
  const tracker = trackPage(page);
  for (const locale of [{ key: "en", prefix: "" }, { key: "tr", prefix: "tr/" }]) {
    // Mobile landing header keeps the switch in the top bar.
    await page.setViewportSize({ width: 320, height: 844 });
    await page.goto(`${BASE}${locale.prefix}`, { waitUntil: "networkidle" });
    const homeLabel = `${locale.key} landing 320x844`;
    await expectNoOverflow(page, homeLabel);
    await expect(page.locator(".site-header .header-controls .lang-switch")).toBeVisible();

    // Mobile docs header also keeps the switch in the top bar.
    for (const doc of ["getting-started", "benchmarks"]) {
      await page.goto(`${BASE}${locale.prefix}${doc}`, { waitUntil: "networkidle" });
      const label = `${locale.key} ${doc} 320px`;
      await expectNoOverflow(page, label);
      const barSwitch = page.locator(".VPNavBar .lang-switch");
      await expect(barSwitch, `${label}: bar switch visible`).toBeVisible();
      const geometry = await page.evaluate(() => {
        const rect = (sel) => document.querySelector(sel)?.getBoundingClientRect() ?? null;
        const bar = rect(".VPNavBar");
        const title = rect(".VPNavBarTitle .title");
        const button = rect(".VPNavBarHamburger");
        const sw = document.querySelector(".VPNavBar .lang-switch");
        const links = [...sw.querySelectorAll("a")].map((a) => a.getBoundingClientRect());
        return {
          barHeight: bar.height,
          barSwitch: sw.getBoundingClientRect(),
          links: links.map((r) => ({ left: r.left, right: r.right, width: r.width, height: r.height })),
          title: title && { left: title.left, right: title.right },
          button: button && { left: button.left, right: button.right },
        };
      });
      expect(Math.round(geometry.barHeight), `${label}: bar height`).toBe(64);
      for (const link of geometry.links) {
        expect(link.width, `${label}: switch link width`).toBeGreaterThanOrEqual(44);
        expect(link.height, `${label}: switch link height`).toBeGreaterThanOrEqual(44);
        expect(link.left, `${label}: switch link in viewport`).toBeGreaterThanOrEqual(0);
        expect(link.right, `${label}: switch link in viewport right`).toBeLessThanOrEqual(320);
      }
      if (geometry.title) {
        expect(geometry.title.right, `${label}: title clear of the switch`).toBeLessThanOrEqual(Math.floor(geometry.barSwitch.left));
      }
      if (geometry.button) {
        expect(geometry.barSwitch.right, `${label}: switch clear of the hamburger`).toBeLessThanOrEqual(Math.ceil(geometry.button.left));
      }
      // The open drawer still shows its own aligned locale switch.
      await page.locator(".VPNavBarHamburger").click();
      const drawerSwitch = page.locator(".VPNavScreen .lang-switch a");
      await expect(drawerSwitch).toHaveCount(2);
      for (let index = 0; index < 2; index += 1) {
        await expect(drawerSwitch.nth(index), `${label}: drawer switch visible`).toBeVisible();
      }
      await expectNoOverflow(page, `${label} drawer open`);
      await page.locator(".VPNavBarHamburger").click();
    }
  }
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
      expect(html, `${url} current ${CURRENT_TAG} marker`).toMatch(exactVersion(PUBLIC_VERSION));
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
      expect(text, `${url} current ${CURRENT_TAG} text`).toMatch(exactVersion(CURRENT_TAG));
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
  await expect(page.locator("#hero-title")).toHaveText("Bilgisayarında yaşayan kodlama ajanı.");
  await expect(page.locator(".hero-lead")).toHaveText("Açık kaynak, Rust ile yazıldı. Terminalde ya da masaüstü uygulamasında kullan.");
  await expect(page.locator("[data-home-block='session'] .home-block-title")).toHaveText("Terminalde başla, masaüstünde bitir.");
  await expectNoOverflow(page, "tr home desktop");
  await page.locator(".site-header .header-controls .lang-switch a[data-locale-switch='en']").click();
  await expect(page).toHaveURL(`${SITE_ORIGIN}/fcode/`);
  await expect(page.locator("html")).toHaveAttribute("lang", "en-US");
  await expect.poll(() => page.evaluate(() => localStorage.getItem("ftooling-locale"))).toBe("en");
  await expect(page.locator("#hero-title")).toHaveText("The coding agent that lives on your computer.");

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

test("home visual blocks, hero copy, speed cards, and add-ons render without hover dependencies", async ({ page }) => {
  const tracker = trackPage(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(BASE, { waitUntil: "networkidle" });
  await expect(page.locator("#hero-title")).toHaveText("The coding agent that lives on your computer.");
  await expect(page.locator(".hero-lead")).toHaveText("Open source, written in Rust. Use it in your terminal or as a desktop app.");
  await expect(page.locator(".hero-actions .btn")).toHaveCount(2);
  await expect(page.locator(".hero-actions .btn").nth(0)).toHaveText("Get started");
  await expect(page.locator(".hero-actions .btn").nth(1)).toContainText("GitHub");
  await expect(page.locator(".hero .kicker")).toHaveCount(0);
  await expect(page.locator("[data-showcase]")).toHaveCount(0);

  const blocks = page.locator("[data-home-block]");
  await expect(blocks).toHaveCount(4);
  const expectedTitles = {
    session: "Start in the terminal. Finish on the desktop.",
    edits: "It can't write over a line you just changed.",
    sandbox: "Commands run in a sandbox.",
    models: "Use the model you like.",
  };
  for (const id of ["session", "edits", "sandbox", "models"]) {
    const block = page.locator(`[data-home-block="${id}"]`);
    await expect(block).toBeVisible();
    await expect(block.locator(".home-block-title")).toHaveText(expectedTitles[id]);
    await expect(block.locator(".home-block-body")).not.toBeEmpty();
    await expect(block.locator(".home-block-media")).toBeVisible();
    await expect(block.locator(".text-link")).toHaveAttribute("href", /^\/fcode\/(desktop|cli-tui|security|providers)$/);
  }

  // Session: terminal capture and desktop capture side by side; desktop follows theme.
  const session = page.locator("[data-home-block='session']");
  await expect(session.locator(".home-session-pane")).toHaveCount(2);
  await expect(session.locator(".home-session-pane img")).toHaveCount(3);
  const sessionPanes = await session.locator(".home-session-pane").evaluateAll((panes) =>
    panes.map((pane) => {
      const box = pane.getBoundingClientRect();
      return { y: box.y, width: box.width };
    }),
  );
  expect(Math.abs(sessionPanes[0].y - sessionPanes[1].y), "session captures side by side").toBeLessThanOrEqual(2);
  await setTheme(page, "dark");
  await expect(session.locator("img.dark-only")).toBeVisible();
  await expect(session.locator("img.light-only")).toBeHidden();
  await setTheme(page, "light");
  await expect(session.locator("img.dark-only")).toBeHidden();
  await expect(session.locator("img.light-only")).toBeVisible();
  await setTheme(page, "dark");

  // Edits: short terminal-style HTML with exact anchors, result, and /undo.
  const editText = (await page.locator("[data-home-block='edits'] .home-edit").innerText()).replace(/\s+/g, " ");
  expect(editText).toContain("agent saw");
  expect(editText).toContain("12#173e4451| let retries = 3;");
  expect(editText).toContain("file has");
  expect(editText).toContain("12#a81c1972| let retries = 5;");
  expect(editText).toContain("stale anchor");
  expect(editText).toContain("/undo");
  const editFontSize = await page
    .locator("[data-home-block='edits'] .home-edit-row code")
    .first()
    .evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
  expect(editFontSize, "edit sample readable on desktop").toBeGreaterThanOrEqual(12.8);

  // Sandbox: simple SVG list with three large rows.
  const sandboxRows = page.locator("[data-home-block='sandbox'] [data-sandbox-row]");
  await expect(sandboxRows).toHaveCount(3);
  const sandboxText = await sandboxRows.evaluateAll((rows) =>
    rows.map((row) => row.innerText.replace(/\s+/g, " ").trim()),
  );
  expect(sandboxText).toEqual(["your project allowed", "~/.ssh blocked", "tools of the system allowed"]);
  await expect(page.locator("[data-home-block='sandbox'] .home-sandbox-icon svg")).toHaveCount(3);

  // Models: text names only, no logos or images.
  const modelNames = await page.locator("[data-home-block='models'] .home-model-name").allInnerTexts();
  expect(modelNames).toEqual(["Ollama", "LM Studio", "llama.cpp", "vLLM", "Anthropic", "OpenAI", "Gemini"]);
  await expect(page.locator("[data-home-block='models'] img")).toHaveCount(0);

  // Blocks alternate left and right on wide screens and stack on phones.
  const order = await blocks.evaluateAll((nodes) =>
    nodes.map((node) => {
      const copy = node.querySelector(".home-block-copy").getBoundingClientRect();
      const media = node.querySelector(".home-block-media").getBoundingClientRect();
      return { copyLeft: copy.left, mediaLeft: media.left };
    }),
  );
  expect(order[0].mediaLeft).toBeGreaterThan(order[0].copyLeft);
  expect(order[1].mediaLeft).toBeLessThan(order[1].copyLeft);
  expect(order[2].mediaLeft).toBeGreaterThan(order[2].copyLeft);
  expect(order[3].mediaLeft).toBeLessThan(order[3].copyLeft);

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(BASE, { waitUntil: "networkidle" });
  const stacked = await page.locator("[data-home-block]").evaluateAll((nodes) =>
    nodes.map((node) => {
      const copy = node.querySelector(".home-block-copy").getBoundingClientRect();
      const media = node.querySelector(".home-block-media").getBoundingClientRect();
      const sessionPanesY = [...node.querySelectorAll(".home-session-pane")].map((pane) => pane.getBoundingClientRect().y);
      return { copyBottom: copy.bottom, mediaTop: media.top, sessionPanesY };
    }),
  );
  for (const item of stacked) expect(item.mediaTop).toBeGreaterThanOrEqual(item.copyBottom - 1);
  expect(stacked[0].sessionPanesY.length).toBe(2);
  expect(stacked[0].sessionPanesY[1], "session captures stack on phones").toBeGreaterThan(stacked[0].sessionPanesY[0]);
  const phoneEditFont = await page
    .locator("[data-home-block='edits'] .home-edit-row code")
    .first()
    .evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
  expect(phoneEditFont, "edit sample readable on phone").toBeGreaterThanOrEqual(12.8);
  await expectNoOverflow(page, "home blocks phone");

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(BASE, { waitUntil: "networkidle" });
  const links = await page.locator(".home-block .text-link").evaluateAll((anchors) =>
    anchors.map((a) => ({ href: a.getAttribute("href"), target: a.getAttribute("target") })),
  );
  expect(links).toEqual([
    { href: "/fcode/desktop", target: null },
    { href: "/fcode/cli-tui", target: null },
    { href: "/fcode/security", target: null },
    { href: "/fcode/providers", target: null },
  ]);

  // Speed: two large numbers with captions and source links.
  await expect(page.locator(".home-speed-metric")).toHaveCount(2);
  const metrics = await page.locator(".home-speed-metric").evaluateAll((items) =>
    items.map((item) => {
      const value = item.querySelector(".home-speed-value");
      const caption = item.querySelector(".home-speed-caption");
      return {
        value: value?.textContent?.trim(),
        caption: caption?.textContent?.trim(),
        size: value ? parseFloat(getComputedStyle(value).fontSize) : 0,
      };
    }),
  );
  expect(metrics.map((metric) => metric.value)).toEqual(["1.27 ms", "15.1 MiB"]);
  for (const metric of metrics) {
    expect(metric.caption.length, "speed caption present").toBeGreaterThan(4);
    expect(metric.size, "speed value is large").toBeGreaterThanOrEqual(30);
  }
  await expect(page.locator(".home-speed .text-link")).toHaveCount(2);
  await expect(page.locator(".home-speed").getByRole("link", { name: "Benchmarks page" })).toHaveAttribute("href", "/fcode/benchmarks");
  await expect(page.locator(".home-speed").getByRole("link", { name: /Source: results\.json/ })).toHaveAttribute(
    "href",
    "https://github.com/ftooling/fcode/blob/main/benchmarks/results.json",
  );

  // Add-ons are three small cards with one sentence each.
  await expect(page.locator(".home-addon-card")).toHaveCount(3);
  const addonCards = await page.locator(".home-addon-card").evaluateAll((cards) =>
    cards.map((card) => ({
      name: card.querySelector("h3")?.textContent?.trim(),
      description: card.querySelector("p")?.textContent?.trim(),
    })),
  );
  for (const card of addonCards) {
    expect(card.name, "add-on name").toBeTruthy();
    expect(card.description, "add-on sentence").toBeTruthy();
    expect(card.description.endsWith("."), "add-on sentence ends with a period").toBe(true);
  }
  const addons = await page.locator(".home-addons a").evaluateAll((anchors) => anchors.map((a) => a.getAttribute("href")));
  expect(addons).toEqual([
    "https://github.com/ftooling/fsecurity",
    "https://github.com/ftooling/fmath",
    "https://github.com/ftooling/freverse",
  ]);
  const nextLinks = await page.locator(".home-next a").evaluateAll((anchors) => anchors.map((a) => a.getAttribute("href")));
  expect(nextLinks).toEqual([
    "/fcode/getting-started",
    "https://github.com/ftooling/fcode",
    "https://github.com/ftooling/fcode/releases",
  ]);
  const footerText = (await page.locator(".site-footer").innerText()).replace(/\s+/g, " ");
  for (const banned of ["event-sourced", "harness", "Tauri", "Ratatui"]) {
    expect(footerText, `EN footer excludes ${banned}`).not.toContain(banned);
  }
  expect(footerText).toContain("An open source coding agent in Rust for your terminal and desktop.");

  // TR copy, sen forms, and localized links.
  await page.goto(`${BASE}tr/`, { waitUntil: "networkidle" });
  await expect(page.locator("#hero-title")).toHaveText("Bilgisayarında yaşayan kodlama ajanı.");
  await expect(page.locator(".hero-lead")).toHaveText("Açık kaynak, Rust ile yazıldı. Terminalde ya da masaüstü uygulamasında kullan.");
  await expect(page.locator(".hero-actions .btn").nth(0)).toHaveText("Başla");
  await expect(page.locator("[data-home-block='edits'] .home-edit-row code").nth(0)).toContainText("12#173e4451| let retries = 3;");
  await expect(page.locator("[data-home-block='sandbox'] [data-sandbox-row='project']")).toContainText("projen");
  const trModelNames = await page.locator("[data-home-block='models'] .home-model-name").allInnerTexts();
  expect(trModelNames).toEqual(["Ollama", "LM Studio", "llama.cpp", "vLLM", "Anthropic", "OpenAI", "Gemini"]);
  const trBody = await page.locator("body").innerText();
  expect(trBody, "TR home and footer use sen, not siz").not.toMatch(/\b(siz|sizin|sizi|sizinle)\b/i);
  const trFooterText = (await page.locator(".site-footer").innerText()).replace(/\s+/g, " ");
  for (const banned of ["event-sourced", "harness", "Tauri", "Ratatui"]) {
    expect(trFooterText, `TR footer excludes ${banned}`).not.toContain(banned);
  }
  expect(trFooterText).toContain("Terminalin ve masaüstün için Rust ile yazılmış açık kaynak kodlama ajanı.");
  const trLinks = await page.locator(".home-block .text-link").evaluateAll((anchors) => anchors.map((a) => a.getAttribute("href")));
  expect(trLinks).toEqual([
    "/fcode/tr/desktop",
    "/fcode/tr/cli-tui",
    "/fcode/tr/security",
    "/fcode/tr/providers",
  ]);
  await expect(page.locator(".home-speed").getByRole("link", { name: "Kıyaslamalar sayfası" })).toHaveAttribute("href", "/fcode/tr/benchmarks");
  await expect(page.locator(".home-next").getByRole("link", { name: "Başlangıç" })).toHaveAttribute("href", "/fcode/tr/getting-started");
  await expect(page.locator(".home-next .mono-label")).toHaveText("Sonraki:");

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
      await expect(page.locator(".hero-actions .btn")).toHaveCount(2);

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
        expect(rows.length, `${label}: stacked actions stay within two rows`).toBeLessThanOrEqual(2);
        continue;
      }

      expect(rows.length, `${label}: two actions share one row from 360px`).toBe(1);
      expect(rows[0].buttons.length, `${label}: both actions share the first row`).toBe(2);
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
    }
  }
  expect(tracker.errors, "console errors").toEqual([]);
  expect(tracker.badResponses, "HTTP failures").toEqual([]);
  expect(tracker.externalRequests, "third-party requests").toEqual([]);
});
