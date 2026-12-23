// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// v1.0.4 root-cause UX regression suite: settings navigation and spacing,
// privacy/about panels, markdown release notes, zero-flicker hover, settings
// environment picker, VS Code-style remote explorer, branch switcher,
// reasoning popover, and verbatim path elimination.

import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

const SESSION_ID = "019b0000-0000-7000-8000-000000000001";

test.use({ viewport: { width: 1440, height: 900 } });

async function open(page, scenario = "welcome", session = false) {
  await page.addInitScript(mockDaemon);
  const query = new URLSearchParams({ scenario });
  if (session) query.set("session", SESSION_ID);
  await page.goto(`/?${query.toString()}`, { waitUntil: "networkidle" });
  await page.waitForTimeout(220);
}

async function openSettings(page) {
  await page.click("#side-tabs [data-tab='settings']");
  await expect(page.locator("[data-shell-view='settings'] .settings-hub-nav")).toBeVisible();
}

async function selectSettings(page, section) {
  await page.locator(`[data-shell-view='settings'] .settings-hub-nav [data-settings='${section}']`).click();
  await page.waitForTimeout(120);
}

test("settings keeps sidebar and consistent vertical rhythm across every section", async ({ page }) => {
  await open(page);
  await openSettings(page);
  const sections = ["general", "appearance", "providers", "models", "mcp", "plugins", "skills", "connectors", "automations", "telemetry", "updates", "shortcuts", "about"];
  for (const section of sections) {
    await selectSettings(page, section);
    await expect(page.locator("#sidebar")).toBeVisible();
    await expect(page.locator("[data-shell-view='settings'] .settings-hub-nav")).toBeVisible();
    const report = await page.evaluate(() => {
      const pane = document.querySelector("[data-shell-view='settings'] .settings-hub-pane");
      const hub = pane?.querySelector(".hub-section");
      if (!hub) return { error: "missing hub section" };
      const visible = (el) => {
        if (!el.checkVisibility({ checkVisibilityCSS: true })) return false;
        const rect = el.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      };
      const blocks = [...hub.children].filter(visible);
      const gaps = [];
      for (let index = 1; index < blocks.length; index += 1) {
        const prev = blocks[index - 1].getBoundingClientRect();
        const next = blocks[index].getBoundingClientRect();
        gaps.push(Math.round(next.top - prev.bottom));
      }
      const modelsPage = hub.querySelector(".models-page");
      let modelsHeadingGap = null;
      if (modelsPage) {
        const head = modelsPage.querySelector(".models-page-head")?.getBoundingClientRect();
        const toolbar = modelsPage.querySelector(".models-toolbar")?.getBoundingClientRect();
        if (head && toolbar) modelsHeadingGap = Math.round(toolbar.top - head.bottom);
      }
      return { gaps, modelsHeadingGap, blockCount: blocks.length };
    });
    expect(report.error, `${section}: ${report.error}`).toBeUndefined();
    for (const gap of report.gaps) {
      expect(gap, `${section}: heading/section gap must be >= 16px`).toBeGreaterThanOrEqual(16);
    }
    if (report.modelsHeadingGap !== null) {
      expect(report.modelsHeadingGap, "models heading to toolbar gap").toBeGreaterThanOrEqual(16);
    }
  }
});

test("Automations inside Settings uses the settings nav instead of replacing the shell view", async ({ page }) => {
  await open(page);
  await openSettings(page);
  await selectSettings(page, "automations");
  await expect(page.locator("[data-shell-view='settings']")).toBeVisible();
  await expect(page.locator("[data-shell-view='automations']")).toBeHidden();
  await expect(page.locator("#sidebar")).toBeVisible();
  await expect(page.locator("[data-shell-view='settings'] .settings-hub-nav")).toBeVisible();
  await expect(page.locator("[data-shell-view='settings'] .settings-hub-pane")).toContainText("Automations");
});

test("privacy panel discloses EU cloud, legal guarantees, opt-in toggles, and collapsible OTLP", async ({ page }) => {
  await open(page);
  await openSettings(page);
  await selectSettings(page, "telemetry");
  const pane = page.locator("[data-shell-view='settings'] .settings-hub-pane");
  await expect(pane).toContainText("eu.i.posthog.com");
  await expect(pane).toContainText("$ip: null");
  await expect(pane).toContainText("session replay");
  await expect(pane).toContainText("DO_NOT_TRACK=1");
  await expect(pane).toContainText("FCODE_TELEMETRY=0");
  await expect(pane).toContainText("Never collected");
  const usage = pane.locator("[data-setting='diagnostics_enabled']");
  const crash = pane.locator("[data-setting='crash_reports_enabled']");
  await expect(usage).not.toBeChecked();
  await expect(crash).not.toBeChecked();
  const advanced = pane.locator("[data-privacy-advanced]");
  await expect(advanced).not.toHaveAttribute("open", "");
  await expect(advanced.locator("#telemetry-otlp-form")).toBeHidden();
  await advanced.locator("summary").click();
  await expect(advanced.locator("#telemetry-otlp-form")).toBeVisible();
  await expect(pane.locator("a[data-external-link]").first()).toHaveAttribute("href", /ftooling\.dev\/fcode\/privacy/);
  await usage.check();
  await crash.check();
  await page.reload({ waitUntil: "networkidle" });
  await openSettings(page);
  await selectSettings(page, "telemetry");
  await expect(page.locator("[data-shell-view='settings'] [data-setting='diagnostics_enabled']")).toBeChecked();
  await expect(page.locator("[data-shell-view='settings'] [data-setting='crash_reports_enabled']")).toBeChecked();
});

test("About panel shows system info, copies Markdown, links externally, and opens release notes and bugs", async ({ page }) => {
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await open(page);
  await openSettings(page);
  await selectSettings(page, "about");
  const pane = page.locator("[data-shell-view='settings'] .settings-hub-pane");
  await expect(pane).toContainText("v1.0.6");
  await expect(pane).toContainText("a1b2c3d");
  await expect(pane).toContainText("x86_64-unknown-linux-gnu");
  await expect(pane).toContainText("linux / x86_64");
  await expect(pane).not.toContainText("Cordis");
  const links = pane.locator(".about-link-grid a");
  const hrefs = await links.evaluateAll((nodes) => nodes.map((node) => node.getAttribute("href")));
  expect(hrefs).toContain("https://ftooling.dev/fcode/");
  expect(hrefs).toContain("https://github.com/ftooling/fcode");
  expect(hrefs).toContain("https://ftooling.dev/fcode/privacy");
  expect(hrefs.some((href) => href?.includes("LICENSE"))).toBe(true);

  await pane.locator("[data-action='about-copy-system-info']").click();
  await expect(page.locator("#toast")).toContainText("System info copied");
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  expect(copied).toContain("fcode system info");
  expect(copied).toContain("a1b2c3d");
  expect(copied).toContain("x86_64-unknown-linux-gnu");

  await pane.locator("[data-action='about-report-bug']").click();
  await expect.poll(() => page.evaluate(() => (window.__FCODE_OPENED_URLS ?? []).length)).toBeGreaterThan(0);
  const opened = await page.evaluate(() => window.__FCODE_OPENED_URLS.at(-1));
  expect(opened).toContain("github.com/ftooling/fcode/issues/new");
  expect(decodeURIComponent(opened)).toContain("Bug report");

  await pane.locator("[data-action='about-release-notes']").click();
  const notesModal = page.locator(".release-notes-modal .onboarding-card");
  await expect(notesModal).toBeVisible();
  await expect(notesModal.locator(".markdown-body h2").first()).toHaveText("What's Changed");
  await expect(notesModal.locator(".markdown-body strong").first()).toHaveText("Provider recovery");
  const notesText = await notesModal.innerText();
  expect(notesText).not.toContain("## What's Changed");
  expect(notesText).not.toContain("<!-- Release notes generated");
  await notesModal.locator("[data-release-notes-close]").click();

  await pane.locator("[data-action='about-check-updates']").click();
  await expect(page.locator(".updater-modal .onboarding-card")).toBeVisible();
  await page.locator(".updater-modal [data-updater-close]").click();
});

test("in-app release notes render Markdown in Updates settings and the notes modal", async ({ page }) => {
  await open(page, "update");
  await openSettings(page);
  await selectSettings(page, "updates");
  const card = page.locator("[data-shell-view='settings'] [data-updater-card]");
  await expect(card).toBeVisible();
  await expect(card.locator(".updater-notes h2").first()).toHaveText("What's Changed");
  await expect(card.locator(".updater-notes strong").first()).toHaveText("Faster artifact previews");
  await expect(card.locator(".updater-notes a").first()).toHaveAttribute("href", /github\.com\/ftooling\/fcode\/pull\/20/);
  const raw = await card.locator(".updater-notes").innerText();
  expect(raw).not.toContain("## What's Changed");
  expect(raw).not.toContain("<!-- Release notes generated");
  await card.locator("[data-update-notes]").click();
  const notesModal = page.locator(".release-notes-modal .onboarding-card");
  await expect(notesModal).toBeVisible();
  await expect(notesModal.locator(".markdown-body h2").first()).toHaveText("What's Changed");
  await notesModal.locator("[data-release-notes-close]").click();
});

test("project row hover never shifts geometry or flickers across coordinates", async ({ page }) => {
  await open(page, "wsl", false);
  const selector = "#project-tree [data-project-node*='fcode-dev']";
  await expect(page.locator(selector)).toBeVisible();
  const measure = () =>
    page.evaluate((nodeSelector) => {
      const element = document.querySelector(nodeSelector);
      if (!element) return null;
      const rect = (childSelector) => {
        const el = element.querySelector(childSelector);
        const r = el.getBoundingClientRect();
        return { left: r.left, top: r.top, width: r.width, height: r.height };
      };
      const actions = element.querySelector(".project-row-actions");
      return {
        row: rect(".project-row"),
        head: rect(".project-node-head"),
        badge: rect(".env-badge"),
        count: rect(".tree-count"),
        opacity: actions ? Number.parseFloat(getComputedStyle(actions).opacity) : 0,
      };
    }, selector);
  const initial = await measure();
  expect(initial).not.toBeNull();
  const box = await page.locator(selector).boundingBox();
  expect(box).not.toBeNull();
  for (let step = 0; step < 12; step += 1) {
    const ratio = step / 11;
    const x = box.x + Math.max(4, Math.min(box.width - 4, box.width * (0.15 + ratio * 0.75)));
    const y = box.y + box.height * (step % 2 === 0 ? 0.35 : 0.65);
    await page.mouse.move(x, y);
    const sample = await measure();
    expect(sample).not.toBeNull();
    for (const key of ["row", "head", "badge", "count"]) {
      const detail = `${key} initial=${JSON.stringify(initial[key])} sample=${JSON.stringify(sample[key])} step=${step}`;
      expect(Math.abs(sample[key].left - initial[key].left), `left changed: ${detail}`).toBeLessThan(0.6);
      expect(Math.abs(sample[key].width - initial[key].width), `width changed: ${detail}`).toBeLessThan(0.6);
      expect(Math.abs(sample[key].height - initial[key].height), `height changed: ${detail}`).toBeLessThan(0.6);
    }
  }
  await expect
    .poll(async () => (await measure())?.opacity ?? 0, { timeout: 2000 })
    .toBeGreaterThan(0.95);
});

test("sidebar environment picker opens from Settings and auto-loads remote home with breadcrumbs, filter, and keyboard nav", async ({ page }) => {
  await open(page);
  await openSettings(page);
  const sidebarEnv = page.locator("#environment-pill-sidebar");
  await sidebarEnv.click();
  const envMenu = page.locator("#env-menu");
  await expect(envMenu).toBeVisible();
  const menuBox = await envMenu.boundingBox();
  expect(menuBox.x).toBeGreaterThanOrEqual(8);
  expect(menuBox.y).toBeGreaterThanOrEqual(8);
  await envMenu.locator("[data-picker-item='wsl:Ubuntu-24.04']").click();

  const modal = page.locator("#modal");
  await expect(modal).toBeVisible();
  const browser = modal.locator("#remote-browser");
  await expect(browser).toBeVisible();
  const pathLabel = browser.locator(".remote-browser-path");
  await expect(pathLabel).toContainText("/home/user");
  await expect(browser.locator(".remote-browser-breadcrumbs [data-rb-crumb]").first()).toBeVisible();
  await expect(browser.locator("[data-rb-recent]").filter({ hasText: "/home/user" }).first()).toBeVisible();

  const entries = browser.locator("[data-rb-entry]");
  await expect(entries).toHaveCount(2);
  await browser.locator("[data-rb-filter]").fill("web");
  await expect(browser.locator("[data-rb-entry]")).toHaveCount(1);
  await expect(browser.locator("[data-rb-entry]")).toContainText("websites");
  await browser.locator("[data-rb-filter]").fill("");
  await expect(browser.locator("[data-rb-entry]")).toHaveCount(2);

  await browser.locator("[data-rb-entry]").first().click();
  await expect(pathLabel).toContainText("/home/user/fcode");
  await expect(browser.locator("[data-rb-recent]").filter({ hasText: "/home/user/fcode" })).toBeVisible();
  await expect(browser.locator("[data-rb-recent]").filter({ hasText: "/home/user" }).first()).toBeVisible();

  await browser.locator("[data-rb-crumb]", { hasText: "home" }).click();
  await expect(pathLabel).toContainText("/home");
  await browser.locator("[data-rb-up]").click();
  await expect(pathLabel).toContainText("/");
  await browser.locator("[data-rb-home]").click();
  await expect(pathLabel).toContainText("/home/user");

  await browser.locator("[data-rb-entry]").first().focus();
  await page.keyboard.press("Enter");
  await expect(pathLabel).toContainText("/home/user/fcode");
  await browser.locator("[data-rb-entry]", { hasText: "websites" }).dblclick();
  await expect(pathLabel).toContainText("/home/user/fcode/websites");

  await browser.locator("[data-rb-select]").click();
  await expect(modal).toBeHidden();
  await expect(page.locator("#workspace-path")).toContainText("wsl://Ubuntu-24.04/home/user/fcode/websites");

  await sidebarEnv.click();
  await expect(envMenu).toBeVisible();
  await envMenu.locator("[data-picker-item='local']").click();
  await expect(page.locator("#environment")).toContainText("This Computer");
});

test("single-repo branch switcher lists branches, switches, and creates a branch", async ({ page }) => {
  await open(page);
  await page.click("#deck-branch");
  const menu = page.locator("#repo-menu");
  await expect(menu).toBeVisible();
  await expect(menu.locator(".picker-title")).toContainText("Switch branch");
  await expect(menu.locator("[data-picker-item^='branch:']")).toHaveCount(3);
  await expect(menu.locator("[data-picker-item='branch:main']")).toHaveClass(/is-current/);
  await menu.locator("[data-picker-item='branch:feat/v1.0.4']").click();
  await expect(page.locator("#deck-branch-name")).toContainText("feat/v1.0.4");
  await expect(page.locator("#toast")).toContainText("Switched to feat/v1.0.4");

  await page.click("#deck-branch");
  await expect(menu).toBeVisible();
  await menu.locator("[data-picker-item='__new_branch__']").click();
  const form = page.locator("#create-branch-form");
  await expect(form).toBeVisible();
  await form.locator("#new-branch-name").fill("feat/new-ui");
  await form.locator("button[type='submit']").click();
  await expect(page.locator("#deck-branch-name")).toContainText("feat/new-ui");
  await expect(page.locator("#toast")).toContainText("feat/new-ui");
});

test("multi-repo picker shows repositories and branches, warns on dirty tree, and switches branch", async ({ page }) => {
  await open(page, "multirepo", true);
  await page.click("#deck-branch");
  const menu = page.locator("#repo-menu");
  await expect(menu).toBeVisible();
  await expect(menu.locator(".picker-title")).toContainText("Repositories & Branches");
  await expect(menu.locator("[data-picker-item^='repo:']")).toHaveCount(3);
  await menu.locator("[data-picker-item='repo:/workspace/Websites/Memoryze']").click();
  await expect(menu).toBeVisible();
  await expect(menu.locator(".picker-section-title", { hasText: "Memoryze" })).toBeVisible();
  await expect(menu.locator("[data-picker-item='branch:feat/v2']")).toHaveClass(/is-current/);
  await menu.locator("[data-picker-item='branch:main']").click();
  const confirm = page.locator("[data-confirm-modal]");
  await expect(confirm).toBeVisible();
  await confirm.click();
  await expect(page.locator("#topbar-branch")).toContainText("Memoryze");
  await expect(page.locator("#topbar-branch")).toContainText("main");
  await expect(page.locator("#toast")).toContainText("Switched to main");
});

test("reasoning pill opens a FloatingSurface picker with descriptions, checkmarks, keyboard navigation, and clamping", async ({ page }) => {
  await open(page);
  const pill = page.locator("#reasoning-pill");
  await pill.click();
  const menu = page.locator("#reasoning-menu");
  await expect(menu).toBeVisible();
  await expect(menu.locator("[data-reasoning-option]")).toHaveCount(5);
  await expect(menu.locator("[data-reasoning-option='high']")).toHaveAttribute("aria-checked", "true");
  await expect(menu.locator("[data-reasoning-option='high']")).toContainText("Deeper planning");
  const box = await menu.boundingBox();
  expect(box.x).toBeGreaterThanOrEqual(8);
  expect(box.y).toBeGreaterThanOrEqual(8);
  expect(box.x + box.width).toBeLessThanOrEqual(1440 - 8 + 1);
  expect(box.y + box.height).toBeLessThanOrEqual(900 - 8 + 1);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(menu).toBeHidden();
  await expect(pill).toContainText("max");
  await pill.click();
  await expect(menu).toBeVisible();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(pill).toContainText("ultra");
  await pill.click();
  await menu.locator("[data-reasoning-option='low']").click();
  await expect(menu).toBeHidden();
  await expect(pill).toContainText("low");
});

test("reasoning picker localizes labels and descriptions in Turkish", async ({ page }) => {
  await open(page);
  await openSettings(page);
  await selectSettings(page, "general");
  await page.locator("[data-shell-view='settings'] [data-set-locale='tr']").click();
  await page.click("#side-tabs [data-tab='sessions']");
  await page.click("#reasoning-pill");
  const menu = page.locator("#reasoning-menu");
  await expect(menu).toBeVisible();
  await expect(menu).toContainText("Akıl yürütme düzeyi");
  await expect(menu.locator("[data-reasoning-option='high']")).toContainText("derin planlama");
});

test("verbatim UNC paths never leak into sidebar, titles, attributes, or session info", async ({ page }) => {
  await open(page, "verbatim");
  const bodyText = await page.evaluate(() => document.body.innerText);
  expect(bodyText).not.toContain("\\\\?\\");
  const rawTitles = await page.evaluate(() => [...document.querySelectorAll("[title]")].map((el) => el.getAttribute("title") || ""));
  for (const title of rawTitles) expect(title).not.toContain("\\\\?\\");
  expect(await page.title()).not.toContain("\\\\?\\");
  await expect(page.locator("#workspace-path")).toContainText("wsl://fcode-dev/home/user/work/fcode");
  await expect(page.locator("#project-tree")).toContainText("fcode");
  await expect(page.locator("#project-tree")).not.toContainText("\\\\?\\");
  await page.click("#session-info-btn");
  const info = page.locator("#session-info");
  await expect(info).toBeVisible();
  await expect(info).not.toContainText("\\\\?\\");
  await expect(info).toContainText("wsl://fcode-dev/home/user/work/fcode");
});
