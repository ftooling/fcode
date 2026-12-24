#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Validate the built VitePress sitemap and robots.txt so stale or broken
// sitemap paths fail CI before deployment.

import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(root, "website/.vitepress/dist");
const sitemapPath = join(dist, "sitemap.xml");
const robotsPath = join(root, "website/public/robots.txt");
const failures = [];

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
  const blocks = [...xml.matchAll(/<url>([\s\S]*?)<\/url>/g)].map((match) => match[1]);
  for (const block of blocks) {
    const loc = block.match(/<loc>([^<]+)<\/loc>/)?.[1] ?? "unknown";
    const isTr = loc.startsWith("https://ftooling.dev/fcode/tr/");
    for (const lang of ["en", "tr", "x-default"]) {
      if (!block.includes(`hreflang="${lang}"`)) {
        failures.push(`sitemap.xml ${loc} missing alternate hreflang=${lang}`);
      }
    }
    const enHref = block.match(/hreflang="en" href="([^"]+)"/)?.[1] ?? "";
    const trHref = block.match(/hreflang="tr" href="([^"]+)"/)?.[1] ?? "";
    const xDefault = block.match(/hreflang="x-default" href="([^"]+)"/)?.[1] ?? "";
    if (isTr && !trHref.startsWith("https://ftooling.dev/fcode/tr/")) {
      failures.push(`sitemap.xml ${loc} Turkish alternate points outside /fcode/tr/`);
    }
    if (!isTr && enHref !== loc) {
      failures.push(`sitemap.xml ${loc} English alternate does not match loc`);
    }
    if (xDefault !== enHref) {
      failures.push(`sitemap.xml ${loc} x-default must equal English alternate`);
    }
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
