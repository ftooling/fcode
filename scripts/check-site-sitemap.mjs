#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Validate the built VitePress sitemap and robots.txt so stale or broken
// sitemap paths fail CI before deployment.

import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(root, "website/.vitepress/dist");
const sitemapPath = join(dist, "sitemap.xml");
const robotsPath = join(root, "website/public/robots.txt");
const failures = [];

function discoverRoutes() {
  const en = new Set();
  const tr = new Set();
  function walk(dir, rel = "") {
    if (!existsSync(dir)) return;
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.isDirectory()) {
        if (rel === "" && (entry.name === "assets" || entry.name === "demo" || entry.name === "fonts")) continue;
        walk(join(dir, entry.name), rel ? `${rel}/${entry.name}` : entry.name);
        continue;
      }
      if (!entry.name.endsWith(".html")) continue;
      const path = rel ? `${rel}/${entry.name}` : entry.name;
      if (path === "404.html") continue;
      if (path.startsWith("tr/")) {
        const route = path.slice(3).replace(/\.html$/, "");
        tr.add(route === "index" ? "" : route);
      } else {
        const route = path.replace(/\.html$/, "");
        en.add(route === "index" ? "" : route);
      }
    }
  }
  walk(dist);
  return { en, tr };
}

if (!existsSync(sitemapPath)) {
  failures.push("missing website/.vitepress/dist/sitemap.xml; run website build first");
} else {
  const xml = readFileSync(sitemapPath, "utf8");
  if (!xml.trimStart().startsWith("<?xml")) failures.push("sitemap.xml has no XML declaration");
  if (!xml.includes("<urlset")) failures.push("sitemap.xml has no <urlset>");
  const urls = [...xml.matchAll(/<loc>([^<]+)<\/loc>/g)].map((match) => match[1]);
  if (urls.length < 28) failures.push(`sitemap.xml has too few URLs: ${urls.length} (expected EN + TR pages)`);
  if (!urls.every((url) => url.startsWith("https://ftooling.dev/fcode/"))) {
    failures.push("sitemap.xml contains a URL outside https://ftooling.dev/fcode/");
  }
  const required = [
    "https://ftooling.dev/fcode/",
    "https://ftooling.dev/fcode/getting-started",
    "https://ftooling.dev/fcode/privacy",
    "https://ftooling.dev/fcode/tr/",
    "https://ftooling.dev/fcode/tr/getting-started",
    "https://ftooling.dev/fcode/tr/privacy",
  ];
  for (const url of required) {
    if (!urls.includes(url)) failures.push(`sitemap.xml is missing ${url}`);
  }
  const base = "https://ftooling.dev/fcode";
  const { en, tr } = discoverRoutes();
  for (const route of en) {
    if (!tr.has(route)) failures.push(`locale parity: TR page missing for route '${route || "home"}'`);
  }
  for (const route of tr) {
    if (!en.has(route)) failures.push(`locale parity: EN page missing for route '${route || "home"}'`);
  }
  const expectedUrls = new Set([
    ...[...en].map((route) => (route ? `${base}/${route}` : `${base}/`)),
    ...[...tr].map((route) => (route ? `${base}/tr/${route}` : `${base}/tr/`)),
  ]);
  const actualUrls = new Set(urls);
  if (actualUrls.size !== urls.length) failures.push("sitemap.xml contains duplicate URLs");
  for (const url of expectedUrls) {
    if (!actualUrls.has(url)) failures.push(`sitemap.xml is missing built URL ${url}`);
  }
  for (const url of actualUrls) {
    if (!expectedUrls.has(url)) failures.push(`sitemap.xml contains URL with no built page ${url}`);
  }
  if (!xml.includes('xmlns:xhtml="http://www.w3.org/1999/xhtml"')) {
    failures.push("sitemap.xml is missing the xhtml namespace for alternates");
  }
  const blocks = [...xml.matchAll(/<url>([\s\S]*?)<\/url>/g)].map((match) => match[1]);
  for (const block of blocks) {
    const loc = block.match(/<loc>([^<]+)<\/loc>/)?.[1] ?? "unknown";
    const isTr = loc === `${base}/tr/` || loc.startsWith(`${base}/tr/`);
    const relative = isTr ? loc.slice(`${base}/tr/`.length) : loc.slice(`${base}/`.length);
    const route = relative.replace(/\/$/, "");
    const enHref = route ? `${base}/${route}` : `${base}/`;
    const trHref = route ? `${base}/tr/${route}` : `${base}/tr/`;
    for (const [lang, expected] of [["en", enHref], ["tr", trHref], ["x-default", enHref]]) {
      const pattern = new RegExp(`<xhtml:link rel="alternate" hreflang="${lang}" href="${expected.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}"/>`);
      if (!pattern.test(block)) {
        failures.push(`sitemap.xml ${loc} missing exact alternate hreflang=${lang} href=${expected}`);
      }
    }
    if (!actualUrls.has(enHref)) failures.push(`sitemap.xml ${loc} EN alternate target ${enHref} has no built page`);
    if (!actualUrls.has(trHref)) failures.push(`sitemap.xml ${loc} TR alternate target ${trHref} has no built page`);
  }
}

if (!existsSync(robotsPath)) {
  failures.push("missing website/public/robots.txt");
} else {
  const robots = readFileSync(robotsPath, "utf8");
  if (!robots.includes("Sitemap: https://ftooling.dev/fcode/sitemap.xml")) {
    failures.push("robots.txt does not advertise https://ftooling.dev/fcode/sitemap.xml");
  }
}

if (failures.length) {
  for (const failure of failures) console.error(`SITEMAP_FAIL: ${failure}`);
  process.exit(1);
}
const xml = readFileSync(sitemapPath, "utf8");
console.log(`SITEMAP_OK: ${[...xml.matchAll(/<loc>/g)].length} URLs validated`);
