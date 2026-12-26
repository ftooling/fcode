// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

const VIEWPORTS = [
  { width: 960, height: 700, name: "960x700" },
  { width: 1120, height: 760, name: "1120x760" },
  { width: 1280, height: 800, name: "1280x800" },
  { width: 1440, height: 900, name: "1440x900" },
  { width: 1920, height: 1080, name: "1920x1080" },
];
const THEMES = ["dark", "light"];
const SCENARIOS = ["welcome", "chat", "approval", "swarm"];
const SESSION_ID = "019b0000-0000-7000-8000-000000000001";

function url(scenario) {
  // Welcome and the composer journey start in the lazy draft workspace. The
  // journal-backed scenarios deep-link to an explicit session instead of
  // relying on eager session creation at launch.
  return scenario === "welcome" || scenario === "slow"
    ? `/?scenario=${scenario}`
    : `/?scenario=${scenario}&session=${SESSION_ID}`;
}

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
          tag: element.tagName,
          id: element.id,
          text: (element.getAttribute("aria-label") || element.textContent || "").trim().slice(0, 40),
          x: Math.round(rect.x),
          y: Math.round(rect.y),
          w: Math.round(rect.width),
          h: Math.round(rect.height),
          right: Math.round(rect.right),
          bottom: Math.round(rect.bottom),
        };
      });
    const tiny = interactive.filter((item) => item.w < 28 || item.h < 28);
    const offscreen = interactive.filter((item) => item.x < -1 || item.y < -1 || item.right > window.innerWidth + 1 || item.bottom > window.innerHeight + 1);
    const overlaps = [];
    for (let a = 0; a < interactive.length; a += 1) {
      for (let b = a + 1; b < interactive.length; b += 1) {
        const left = interactive[a];
        const right = interactive[b];
        const dx = Math.min(left.right, right.right) - Math.max(left.x, right.x);
        const dy = Math.min(left.bottom, right.bottom) - Math.max(left.y, right.y);
        if (dx > 4 && dy > 4) {
          overlaps.push(`${left.id || left.tag}:${left.text} <> ${right.id || right.tag}:${right.text}`);
        }
      }
    }
    const modelLabel = document.querySelector("#model-button-label");
    const model = modelLabel ? {
      text: modelLabel.textContent ?? "",
      clipped: modelLabel.scrollWidth > modelLabel.clientWidth + 1,
      ellipsis: getComputedStyle(modelLabel).textOverflow === "ellipsis",
      visible: modelLabel.getBoundingClientRect().width > 0,
    } : null;
    return {
      overflowX: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      bodyOverflowX: document.body.scrollWidth - document.body.clientWidth,
      tiny,
      offscreen,
      overlaps,
      model,
      count: interactive.length,
    };
  });
  expect(report.overflowX, `${label}: horizontal overflow`).toBeLessThanOrEqual(0);
  expect(report.bodyOverflowX, `${label}: body horizontal overflow`).toBeLessThanOrEqual(0);
  expect(report.offscreen, `${label}: off-screen interactive elements`).toEqual([]);
  expect(report.tiny, `${label}: sub-28px hit targets`).toEqual([]);
  expect(report.overlaps, `${label}: overlapping interactive elements`).toEqual([]);
  expect(report.model?.visible, `${label}: composer model label missing`).toBe(true);
  expect(report.model?.text?.length, `${label}: composer model label empty`).toBeGreaterThan(8);
  expect(report.model?.clipped, `${label}: model label clipped`).toBe(false);
  expect(report.model?.ellipsis, `${label}: model label uses ellipsis`).toBe(false);
  expect(report.count, `${label}: no interactive elements found`).toBeGreaterThan(4);
}

for (const viewport of VIEWPORTS) {
  for (const theme of THEMES) {
    for (const scenario of SCENARIOS) {
      test(`geometry ${viewport.name} ${theme} ${scenario}`, async ({ page }) => {
        const errors = [];
        page.on("console", (message) => { if (message.type() === "error") errors.push(message.text()); });
        page.on("pageerror", (error) => errors.push(String(error)));
        await page.setViewportSize({ width: viewport.width, height: viewport.height });
        await page.addInitScript(mockDaemon);
        await page.goto(url(scenario), { waitUntil: "networkidle" });
        await page.waitForTimeout(900);
        if (theme === "light") {
          await page.click("#theme-toggle");
          await page.waitForTimeout(300);
        }
        await audit(page, `${viewport.name} ${theme} ${scenario}`);
        expect(errors, "console errors").toEqual([]);
      });
    }
  }
}

test("inspector drawer opens, contains live agent messages, and closes", async ({ page }) => {
  await page.setViewportSize({ width: 1120, height: 760 });
  await page.addInitScript(mockDaemon);
  await page.goto(url("swarm"), { waitUntil: "networkidle" });
  await expect(page.locator("#swarm-pill")).toHaveCount(0);
  await page.click("[data-action='open-swarm-inspector']");
  await expect(page.locator("#app")).toHaveClass(/inspector-open/);
  await expect(page.locator("#inspector-body")).toContainText("Agent messages");
  await expect(page.locator("#inspector-body")).toContainText("orchestrator");
  await expect(page.locator("#inspector-body")).toContainText("critic → coder-1");
  await page.waitForTimeout(350); // let the drawer finish its 180ms slide-over
  await page.locator("#inspector-close").focus();
  let exitedInspector = false;
  for (let step = 0; step < 12; step += 1) {
    await page.keyboard.press("Tab");
    const inside = await page.evaluate(() => Boolean(document.activeElement?.closest("#inspector")));
    if (!inside) {
      exitedInspector = true;
      break;
    }
  }
  expect(exitedInspector, "non-modal inspector should not trap Tab focus").toBe(true);
  await audit(page, "swarm inspector open");
  await page.keyboard.press("Escape");
  await expect(page.locator("#app")).not.toHaveClass(/inspector-open/);
  await page.click("#inspector-toggle");
  await expect(page.locator("#app")).toHaveClass(/inspector-open/);
  await page.click("#inspector-close");
  await expect(page.locator("#app")).not.toHaveClass(/inspector-open/);
});

test("approval card allow, deny, and inspect paths transition truthfully", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript(mockDaemon);
  await page.goto(url("approval"), { waitUntil: "networkidle" });
  await expect(page.locator(".approval-card")).toContainText("edit_file");
  await page.click("[data-approval-inspect]");
  await expect(page.locator(".approval-args")).toContainText("apps/desktop/src/main.ts");
  await page.click("[data-approval='deny']");
  // v1.0.2: the banner must disappear as soon as the decision is accepted.
  await expect(page.locator(".approval-card")).toHaveCount(0);
  await expect(page.locator("#chat")).toContainText("approval denied");
  await audit(page, "approval denied");
});

test("approval allow path resolves and keeps the session usable", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript(mockDaemon);
  await page.goto(url("approval"), { waitUntil: "networkidle" });
  await page.click("[data-approval='approve']");
  // v1.0.2: the banner must disappear as soon as the decision is accepted.
  await expect(page.locator(".approval-card")).toHaveCount(0);
  await expect(page.locator("#working-bar")).toBeHidden();
});

test("theme choice persists across a reload", async ({ page }) => {
  await page.setViewportSize({ width: 1120, height: 760 });
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=welcome", { waitUntil: "networkidle" });
  await page.click("#theme-toggle");
  await expect(page.locator("body")).toHaveClass(/light/);
  await expect(page.locator("[data-brand='product-mark-light']")).toBeVisible();
  await expect(page.locator("#wordmark .wordmark-formal")).toHaveText("fcode");
  await page.reload({ waitUntil: "networkidle" });
  await expect(page.locator("body")).toHaveClass(/light/);
  await expect(page.locator("[data-brand='product-mark-light']")).toBeVisible();
  await expect.poll(() => page.evaluate(() => localStorage.getItem("fcode-theme"))).toBe("light");
});

test("composer supports slash, mention, permission, theme, and working scanner", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=slow", { waitUntil: "networkidle" });
  const prompt = page.locator("#prompt");
  await prompt.fill("/");
  await expect(page.locator("#slash-menu")).toBeVisible();
  await prompt.fill("@");
  await expect(page.locator("#mention-menu")).not.toBeHidden();
  await prompt.fill("Investigate the approval gate");
  await page.click("#send");
  await expect(page.locator("#working-bar")).toBeVisible();
  await expect(page.locator("#working-scanner")).toBeVisible();
  await expect(page.locator("#working-timer")).toContainText("s");
  const initial = await page.locator("#permission-pill").textContent();
  await page.click("#permission-pill");
  // v1.0.2: the pill opens a selectable mode dropdown instead of cycling.
  await expect(page.locator("#mode-menu")).toBeVisible();
  await expect(page.locator("#permission-pill")).toHaveText(initial ?? "");
  await page.click("#mode-menu [data-mode-option='plan']");
  await expect(page.locator("#mode-menu")).toBeHidden();
  await expect(page.locator("#permission-pill")).toHaveText("Plan");
  await expect(page.locator("#permission-pill")).toHaveAttribute("data-mode", "plan");
  await page.click("#theme-toggle");
  await expect(page.locator("body")).toHaveClass(/light/);
  await page.click("#stop-button");
  await expect(page.locator("#working-bar")).toBeHidden();
});

test("diff viewer preserves old and new line numbers in split mode", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript(mockDaemon);
  await page.goto(url("chat"), { waitUntil: "networkidle" });
  await page.click("#inspector-toggle");
  await page.click("#inspector-tabs [data-panel='diff']");
  await expect(page.locator(".diff-view")).toContainText("const next = true;");
  await page.click("[data-diff-mode='split']");
  const numbers = await page.locator(".diff-split .diff-line .ln").allTextContents();
  expect(numbers).toContain("12");
  expect(numbers.some((value) => value === "13")).toBe(true);
});

test("project tree toggles and workspace actions are reachable", async ({ page }) => {
  await page.setViewportSize({ width: 1120, height: 760 });
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=welcome", { waitUntil: "networkidle" });
  await expect(page.locator("#project-tree")).toContainText("fcode");
  await page.click("#project-tree [data-tree-project='/workspace/fcode']");
  await expect(page.locator("#project-tree")).not.toContainText("terminal grid audit");
  await page.click("#project-tree [data-tree-project='/workspace/fcode']");
  await expect(page.locator("#project-tree")).toContainText("terminal grid audit");
  await expect(page.locator("#workspace-open")).toBeVisible();
  await expect(page.locator("#tree-open")).toBeVisible();
});

test("terminal opens, switches tabs with arrow keys, and closes", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=welcome", { waitUntil: "networkidle" });
  await page.click("#terminal-button");
  await expect(page.locator("#app")).toHaveClass(/terminal-open/);
  await page.locator("#terminal-tab-pty").focus();
  await page.keyboard.press("ArrowRight");
  await expect(page.locator("#terminal-tab-log")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("ArrowLeft");
  await expect(page.locator("#terminal-tab-pty")).toHaveAttribute("aria-selected", "true");
  await page.click("#terminal-close");
  await expect(page.locator("#app")).not.toHaveClass(/terminal-open/);
});

test("settings and mcp views open in persistent AppShell with sidebar visible", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=welcome", { waitUntil: "networkidle" });
  await page.click("#side-tabs [data-tab='mcp']");
  const mcpView = page.locator("[data-shell-view='mcp']");
  await expect(mcpView).toBeVisible();
  await expect(mcpView).toContainText("Native presets");
  for (const preset of ["fcode-filesystem", "fcode-git", "fcode-memory", "fcode-web", "fcode-diagnostics", "fcode-docs"]) {
    await expect(mcpView.locator(`[data-mcp-preset='${preset}']`)).toBeVisible();
  }
  const sidebarBox = await page.locator("#sidebar").boundingBox();
  expect(sidebarBox?.width ?? 0).toBeGreaterThanOrEqual(180);
  await expect(page.locator("#side-panel")).toBeHidden();
});

test("lazy session: launch writes zero sessions and the first message creates exactly one", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=welcome", { waitUntil: "networkidle" });
  await expect(page.locator("#session-id")).toContainText("draft");
  await expect(page.locator("#chat")).toContainText("Onboard the repo");
  expect(await page.evaluate(() => window.__FCODE_SESSION_POSTS.length)).toBe(0);

  await page.locator("#prompt").fill("Draft the release checklist.");
  await page.click("#send");
  await expect.poll(() => page.evaluate(() => window.__FCODE_SESSION_POSTS.length)).toBe(1);
  await expect(page.locator("#session-id")).not.toContainText("draft");
  await expect(page.locator("#session-id")).not.toContainText("019b0000");
  expect(await page.evaluate(() => window.__FCODE_SESSION_POSTS[0])).toMatchObject({
    cwd: "/workspace/fcode",
    title: null,
    prompt: null,
    permission: "auto-edit",
  });
});

test("in-composer model picker shows full routes without ellipsis at all five viewports", async ({ page }) => {
  for (const viewport of VIEWPORTS) {
    await page.setViewportSize({ width: viewport.width, height: viewport.height });
    await page.addInitScript(mockDaemon);
    await page.goto("/?scenario=welcome", { waitUntil: "networkidle" });
    const label = page.locator("#model-button-label");
    const route = (await label.textContent())?.trim() ?? "";
    expect(route).toBe("mock-provider/mock-model-fast");
    const metrics = await label.evaluate((element) => ({
      clipped: element.scrollWidth > element.clientWidth + 1,
      ellipsis: getComputedStyle(element).textOverflow === "ellipsis",
      insideComposer: Boolean(element.closest(".composer-wrap")),
      topbar: Boolean(element.closest(".topbar")),
    }));
    expect(metrics.clipped, `${viewport.name}: full route clipped`).toBe(false);
    expect(metrics.ellipsis, `${viewport.name}: ellipsis applied`).toBe(false);
    expect(metrics.insideComposer, `${viewport.name}: picker must live in the composer`).toBe(true);
    expect(metrics.topbar, `${viewport.name}: picker must not live in the topbar`).toBe(false);

    await page.click("#model-button");
    const menu = page.locator("#model-menu");
    await expect(menu).toBeVisible();
    const box = await menu.boundingBox();
    expect(box.x, `${viewport.name}: model menu left off-screen`).toBeGreaterThanOrEqual(0);
    expect(box.y, `${viewport.name}: model menu top off-screen`).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width, `${viewport.name}: model menu right off-screen`).toBeLessThanOrEqual(viewport.width + 1);
    expect(box.y + box.height, `${viewport.name}: model menu bottom off-screen`).toBeLessThanOrEqual(viewport.height + 1);
    for (const item of await page.locator(".model-route").all()) {
      const itemMetrics = await item.evaluate((element) => ({
        text: element.textContent?.trim() ?? "",
        clipped: element.scrollWidth > element.clientWidth + 1,
        ellipsis: getComputedStyle(element).textOverflow === "ellipsis",
      }));
      expect(itemMetrics.text.length, `${viewport.name}: empty model route`).toBeGreaterThan(8);
      expect(itemMetrics.clipped, `${viewport.name}: ${itemMetrics.text} clipped`).toBe(false);
      expect(itemMetrics.ellipsis, `${viewport.name}: ${itemMetrics.text} ellipsis`).toBe(false);
    }
  }
});

test("keyboard parity shortcuts open palette, draft, sidebar, terminal, reasoning and swarm", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=welcome", { waitUntil: "networkidle" });

  await page.keyboard.press("Control+p");
  await expect(page.locator("#command-palette")).toBeVisible();
  for (let step = 0; step < 4; step += 1) {
    await page.keyboard.press("Tab");
    const inside = await page.evaluate(() => Boolean(document.activeElement?.closest(".command-card")));
    expect(inside, `palette focus escaped on Tab ${step + 1}`).toBe(true);
  }
  await page.keyboard.press("Escape");
  await expect(page.locator("#command-palette")).toBeHidden();

  await page.keyboard.press("Control+b");
  await expect(page.locator("#app")).toHaveClass(/sidebar-collapsed/);
  await page.keyboard.press("Control+b");
  await expect(page.locator("#app")).not.toHaveClass(/sidebar-collapsed/);

  await page.keyboard.press("Control+`");
  await expect(page.locator("#app")).toHaveClass(/terminal-open/);
  await page.keyboard.press("Control+`");
  await expect(page.locator("#app")).not.toHaveClass(/terminal-open/);

  const effort = page.locator("#reasoning-pill");
  const before = await effort.textContent();
  await page.keyboard.press("Control+r");
  await expect(effort).not.toHaveText(before ?? "");

  await page.locator("#prompt").focus();
  await page.keyboard.press("Tab");
  await expect(page.locator("#app")).toHaveClass(/inspector-open/);
  await page.keyboard.press("Escape");
  await expect(page.locator("#app")).not.toHaveClass(/inspector-open/);

  await page.locator("#theme-toggle").focus();
  const permission = page.locator("#permission-pill");
  const mode = await permission.textContent();
  await page.keyboard.press("Shift+Tab");
  await expect(permission).toHaveText(mode ?? "");
  const moved = await page.evaluate(() => document.activeElement?.id);
  expect(moved).not.toBe("theme-toggle");

  await page.locator("#prompt").focus();
  await page.keyboard.press("Shift+Tab");
  await expect(permission).not.toHaveText(mode ?? "");
  await expect(permission).toBeVisible();

  await page.keyboard.press("Control+n");
  await expect(page.locator("#session-id")).toContainText("draft");
  expect(await page.evaluate(() => window.__FCODE_SESSION_POSTS.length)).toBe(0);
});
