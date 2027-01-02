#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Validate the built bilingual VitePress site: EN/TR page parity, html lang,
// canonical and hreflang links, Open Graph/Twitter metadata, JSON-LD, locale
// switcher hrefs and aria-current, cross-site portal link targets, freshness,
// image alt text, single h1, no em dashes, and token contrast ratios.

import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(root, "website/.vitepress/dist");
const site = "https://ftooling.dev/fcode";
const requiredRoutes = [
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
const failures = [];
const stableVersionPattern = /^\d+\.\d+\.\d+$/;
const prereleaseVersionPattern = /^\d+\.\d+\.\d+-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*$/;
const cargoVersion = (() => {
  const match = /^version\s*=\s*"([^"]+)"/m.exec(readFileSync(join(root, "Cargo.toml"), "utf8"));
  return match ? match[1] : null;
})();
if (!cargoVersion) fail("could not read workspace version from Cargo.toml");

// Prerelease workspace versions are not published as the public current
// release, so the public site stays on the latest stable release recorded in
// website/public/releases.json, matching scripts/check-version-parity.sh.
let expectedPublicVersion = cargoVersion;
if (cargoVersion && prereleaseVersionPattern.test(cargoVersion)) {
  try {
    const releases = JSON.parse(readFileSync(join(root, "website/public/releases.json"), "utf8"));
    const releaseVersion = releases?.releases?.[0]?.version;
    if (typeof releaseVersion !== "string" || releaseVersion.length === 0) {
      fail("could not read website/public/releases.json releases[0].version");
      expectedPublicVersion = null;
    } else if (releaseVersion === cargoVersion || stableVersionPattern.test(releaseVersion)) {
      expectedPublicVersion = releaseVersion;
    } else {
      fail(
        `prerelease workspace ${cargoVersion} requires website/public/releases.json releases[0].version to be a stable version or the workspace version (found '${releaseVersion}')`,
      );
      expectedPublicVersion = null;
    }
  } catch (error) {
    fail(`could not read website/public/releases.json (${error})`);
    expectedPublicVersion = null;
  }
} else if (cargoVersion && !stableVersionPattern.test(cargoVersion)) {
  fail(`workspace version '${cargoVersion}' is not a SemVer stable or prerelease version`);
  expectedPublicVersion = null;
}

function discoverRoutes(locale) {
  const prefix = locale === "tr" ? "tr/" : "";
  const baseDir = locale === "tr" ? join(dist, "tr") : dist;
  const routes = new Set();
  if (!existsSync(baseDir)) return routes;
  for (const entry of readdirSync(baseDir, { withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith(".html")) continue;
    if (locale === "en" && entry.name === "404.html") continue;
    const route = entry.name.replace(/\.html$/, "");
    routes.add(route === "index" ? "" : route);
  }
  return [...routes].map((route) => ({ locale, route, prefix }));
}

const discovered = {
  en: new Set(discoverRoutes("en").map((item) => item.route)),
  tr: new Set(discoverRoutes("tr").map((item) => item.route)),
};
for (const route of requiredRoutes) {
  if (!discovered.en.has(route)) fail(`missing built EN page '${route || "home"}'`);
  if (!discovered.tr.has(route)) fail(`missing built TR page '${route || "home"}'`);
}
for (const route of discovered.en) {
  if (!discovered.tr.has(route)) fail(`locale parity: TR missing for '${route || "home"}'`);
}
for (const route of discovered.tr) {
  if (!discovered.en.has(route)) fail(`locale parity: EN missing for '${route || "home"}'`);
}
const pages = [...new Set([...discovered.en, ...discovered.tr])].sort((a, b) => a.localeCompare(b));

function fail(message) {
  failures.push(message);
}

function decodeEntities(value) {
  return value
    .replaceAll("&amp;", "&")
    .replaceAll("&quot;", '"')
    .replaceAll("&#39;", "'")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">");
}

function attr(tag, name) {
  const match = tag.match(new RegExp(`\\s${name}="([^"]*)"`));
  return match ? decodeEntities(match[1]) : null;
}

function anchors(html) {
  return [...html.matchAll(/<a\b[^>]*>/g)].map((match) => match[0]);
}

function findFile(locale, route) {
  const prefix = locale === "tr" ? "tr/" : "";
  const candidates = route
    ? [`${prefix}${route}.html`, `${prefix}${route}/index.html`]
    : [locale === "tr" ? "tr/index.html" : "index.html"];
  for (const candidate of candidates) {
    const full = join(dist, candidate);
    if (existsSync(full)) return full;
  }
  return null;
}

function expectedUrls(route) {
  return {
    en: route ? `${site}/${route}` : `${site}/`,
    tr: route ? `${site}/tr/${route}` : `${site}/tr/`,
  };
}

for (const locale of ["en", "tr"]) {
  const lang = locale === "tr" ? "tr-TR" : "en-US";
  const ogLocale = locale === "tr" ? "tr_TR" : "en_US";
  const altOgLocale = locale === "tr" ? "en_US" : "tr_TR";
  for (const route of pages) {
    const label = `${locale}/${route || "home"}`;
    const file = findFile(locale, route);
    if (!file) {
      fail(`${label}: missing built HTML`);
      continue;
    }
    const html = readFileSync(file, "utf8");
    if (html.includes("\u2014")) {
      fail(`${label}: contains forbidden em dash U+2014`);
    }
    const htmlTag = html.match(/<html\b[^>]*>/)?.[0] ?? "";
    if (attr(htmlTag, "lang") !== lang) {
      fail(`${label}: html lang is ${attr(htmlTag, "lang")}, expected ${lang}`);
    }

    const urls = expectedUrls(route);
    const canonical = locale === "tr" ? urls.tr : urls.en;
    const canonicalLinks = [...html.matchAll(/<link\b[^>]*rel="canonical"[^>]*>/g)].map((m) => attr(m[0], "href"));
    if (canonicalLinks.length !== 1 || canonicalLinks[0] !== canonical) {
      fail(`${label}: canonical is ${JSON.stringify(canonicalLinks)}, expected ${canonical}`);
    }
    for (const [hreflang, expected] of [
      ["en", urls.en],
      ["tr", urls.tr],
      ["x-default", urls.en],
    ]) {
      const links = [...html.matchAll(/<link\b[^>]*rel="alternate"[^>]*>/g)]
        .map((m) => m[0])
        .filter((tag) => attr(tag, "hreflang") === hreflang)
        .map((tag) => attr(tag, "href"));
      if (links.length !== 1 || links[0] !== expected) {
        fail(`${label}: hreflang ${hreflang} is ${JSON.stringify(links)}, expected ${expected}`);
      }
    }
    const meta = (key) => {
      const tags = [...html.matchAll(/<meta\b[^>]*>/g)].map((m) => m[0]);
      const match = tags.find((tag) =>
        key.startsWith("og:") || key.startsWith("article:")
          ? attr(tag, "property") === key
          : attr(tag, "name") === key,
      );
      return match ? attr(match, "content") : null;
    };
    if (meta("og:locale") !== ogLocale) {
      fail(`${label}: og:locale is ${meta("og:locale")}, expected ${ogLocale}`);
    }
    if (meta("og:locale:alternate") !== altOgLocale) {
      fail(`${label}: og:locale:alternate is not ${altOgLocale}`);
    }
    if (meta("og:url") !== canonical) {
      fail(`${label}: og:url is ${meta("og:url")}, expected ${canonical}`);
    }
    if (!meta("twitter:card") || !meta("og:title") || !meta("og:description")) {
      fail(`${label}: incomplete Open Graph/Twitter metadata`);
    }

    const ldBlocks = [...html.matchAll(/<script[^>]*type="application\/ld\+json"[^>]*>([\s\S]*?)<\/script>/g)];
    if (ldBlocks.length === 0) {
      fail(`${label}: missing JSON-LD`);
    } else {
      for (const block of ldBlocks) {
        try {
          const data = JSON.parse(block[1]);
          const graph = Array.isArray(data["@graph"]) ? data["@graph"] : [];
          const software = graph.find((node) => node["@type"] === "SoftwareApplication");
          const org = graph.find((node) => node["@type"] === "Organization");
          if (!software || !org) fail(`${label}: JSON-LD graph missing SoftwareApplication or Organization`);
          if (expectedPublicVersion && software?.softwareVersion !== expectedPublicVersion) {
            fail(`${label}: JSON-LD softwareVersion is ${software?.softwareVersion}, expected ${expectedPublicVersion}`);
          }
          if (software?.url !== `${site}/`) fail(`${label}: JSON-LD SoftwareApplication url must stay canonical English`);
          if (!String(software?.downloadUrl ?? "").startsWith(`${site}/`)) fail(`${label}: JSON-LD downloadUrl must stay on English docs`);
        } catch (error) {
          fail(`${label}: invalid JSON-LD (${error})`);
        }
      }
    }

    const switchTags = anchors(html).filter((tag) => attr(tag, "data-locale-switch"));
    for (const target of ["en", "tr"]) {
      const tag = switchTags.find((candidate) => attr(candidate, "data-locale-switch") === target);
      const expectedHref = target === "en" ? urls.en.replace("https://ftooling.dev", "") : urls.tr.replace("https://ftooling.dev", "");
      if (!tag) {
        fail(`${label}: missing ${target} locale switch link`);
        continue;
      }
      if (attr(tag, "href") !== expectedHref) {
        fail(`${label}: ${target} locale switch href is ${attr(tag, "href")}, expected ${expectedHref}`);
      }
      const active = locale === target;
      if (active && attr(tag, "aria-current") !== "page") {
        fail(`${label}: active locale switch lacks aria-current=page`);
      }
      if (!active && attr(tag, "target") && attr(tag, "target") !== "_self") {
        fail(`${label}: locale switch must stay same-tab`);
      }
    }

    const portal = locale === "tr" ? "https://ftooling.dev/tr/" : "https://ftooling.dev/";
    const blog = locale === "tr" ? "https://ftooling.dev/tr/blog/" : "https://ftooling.dev/blog/";
    const pageAnchors = anchors(html);
    for (const href of [portal, blog]) {
      const matches = pageAnchors.filter((tag) => attr(tag, "href") === href);
      if (matches.length === 0) {
        fail(`${label}: missing portal link ${href}`);
      } else if (!matches.every((tag) => attr(tag, "target") === "_self")) {
        fail(`${label}: portal link ${href} must use target=_self`);
      }
    }
    const wrongPortal =
      locale === "tr" ? "https://ftooling.dev/blog/" : "https://ftooling.dev/tr/blog/";
    if (pageAnchors.some((tag) => attr(tag, "href") === wrongPortal)) {
      fail(`${label}: cross-locale blog link leaked on page`);
    }

    const main = html.match(/<main\b[^>]*>([\s\S]*?)<\/main>/)?.[1] ?? "";
    if (expectedPublicVersion && !main.includes(expectedPublicVersion)) {
      fail(`${label}: main content is missing current public version ${expectedPublicVersion}`);
    }
    if (/\b1\.0\.5\b/.test(html)) {
      fail(`${label}: contains stale 1.0.5 marker`);
    }

    const h1Count = (html.match(/<h1\b/g) ?? []).length;
    if (h1Count !== 1) {
      fail(`${label}: expected exactly one h1, found ${h1Count}`);
    }
    const images = [...html.matchAll(/<img\b[^>]*>/g)].map((m) => m[0]);
    if (images.some((tag) => !/\salt(?=[\s=>])/.test(tag))) {
      fail(`${label}: image without alt attribute`);
    }
    const unnamedButtons = [...html.matchAll(/<button\b[^>]*>([\s\S]*?)<\/button>/g)].filter((match) => {
      const tag = match[0].slice(0, match[0].indexOf(">"));
      const text = match[1].replace(/<[^>]+>/g, "").trim();
      return text.length === 0 && !attr(tag, "aria-label") && !attr(tag, "title");
    });
    if (unnamedButtons.length > 0) {
      fail(`${label}: ${unnamedButtons.length} button(s) without an accessible name`);
    }
    if (route === "" && !html.includes("id=\"main-content\"")) {
      fail(`${label}: home missing #main-content target`);
    }
  }
}

function parseTokenBlock(css, startMarker) {
  const start = css.indexOf(startMarker);
  if (start < 0) return {};
  const open = css.indexOf("{", start);
  const close = css.indexOf("}", open);
  const block = css.slice(open, close);
  const values = {};
  for (const match of block.matchAll(/--(ft-[a-z0-9-]+):\s*(#[0-9a-fA-F]{6})\s*;/g)) {
    values[match[1]] = match[2];
  }
  return values;
}

function luminance(hex) {
  const channels = [1, 3, 5].map((index) => parseInt(hex.slice(index, index + 2), 16) / 255);
  const linear = channels.map((value) =>
    value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4,
  );
  return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
}

function contrast(a, b) {
  const first = luminance(a);
  const second = luminance(b);
  return (Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05);
}

const tokensPath = join(root, "website/.vitepress/theme/tokens.css");
if (!existsSync(tokensPath)) {
  fail("missing tokens.css");
} else {
  const css = readFileSync(tokensPath, "utf8");
  const dark = parseTokenBlock(css, ":root,\n.dark");
  const light = parseTokenBlock(css, "html:not(.dark)");
  for (const pair of [
    ["ft-text-1", "ft-bg"],
    ["ft-text-1", "ft-bg-alt"],
    ["ft-text-2", "ft-bg"],
    ["ft-text-2", "ft-bg-alt"],
    ["ft-text-3", "ft-bg"],
    ["ft-text-3", "ft-bg-alt"],
    ["ft-accent-ink", "ft-bg"],
    ["ft-accent-ink", "ft-bg-alt"],
  ]) {
    for (const [theme, values] of [["dark", dark], ["light", light]]) {
      if (!values[pair[0]] || !values[pair[1]]) {
        fail(`contrast: missing ${theme} token ${pair[0]} or ${pair[1]}`);
        continue;
      }
      const ratio = contrast(values[pair[0]], values[pair[1]]);
      if (ratio < 4.5) {
        fail(`contrast: ${theme} ${pair[0]} on ${pair[1]} is ${ratio.toFixed(2)}:1 (< 4.5)`);
      }
    }
  }
  if (dark["ft-accent-contrast"] && dark["ft-accent"]) {
    const ratio = contrast(dark["ft-accent-contrast"], dark["ft-accent"]);
    if (ratio < 4.5) fail(`contrast: dark button text on accent is ${ratio.toFixed(2)}:1`);
  }
  if (light["ft-accent-contrast"] && light["ft-accent-ink"]) {
    const ratio = contrast(light["ft-accent-contrast"], light["ft-accent-ink"]);
    if (ratio < 4.5) fail(`contrast: light button text on accent-ink is ${ratio.toFixed(2)}:1`);
  }
}

if (failures.length > 0) {
  for (const failure of failures) console.error(`I18N_SEO_FAIL: ${failure}`);
  process.exit(1);
}
console.log(`I18N_SEO_A11Y_OK: ${pages.length * 2} pages validated (lang, canonical, hreflang, JSON-LD, switcher, targets, contrast)`);
