// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// v1.0.4 hardening regressions: Settings layout geometry, chat overflow,
// resumable step-limit pause card, single structured error card, and brand
// logo/wordmark integrity.

import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

const SESSION_ID = "019b0000-0000-7000-8000-000000000001";
const VIEWPORTS = [
  { width: 1280, height: 720, name: "1280x720" },
  { width: 1440, height: 900, name: "1440x900" },
  { width: 1920, height: 1080, name: "1920x1080" },
];
const SECTIONS = ["general", "appearance", "providers", "models", "mcp", "plugins", "skills", "connectors", "automations", "telemetry", "updates", "shortcuts", "about"];

async function open(page, scenario = "welcome", withSession = false) {
  await page.addInitScript(mockDaemon);
  await page.goto(`/?scenario=${scenario}${withSession ? `&session=${SESSION_ID}` : ""}`, { waitUntil: "networkidle" });
  await page.waitForTimeout(180);
}

async function openSettings(page) {
  await page.click("#side-tabs [data-tab='settings']");
  await expect(page.locator("[data-shell-view='settings'] .settings-hub-nav")).toBeVisible();
}

async function openAbout(page) {
  await openSettings(page);
  await page.locator("[data-shell-view='settings'] .settings-hub-nav [data-settings='about']").click();
  await expect(page.locator("[data-shell-view='settings'] .about-hero")).toBeVisible();
}

for (const viewport of VIEWPORTS) {
  test(`v1.0.4 settings panels fill width and reach the bottom at ${viewport.name}`, async ({ page }) => {
    await page.setViewportSize({ width: viewport.width, height: viewport.height });
    await open(page);
    await openSettings(page);
    for (const section of SECTIONS) {
      await page.locator(`[data-shell-view='settings'] .settings-hub-nav [data-settings='${section}']`).click();
      await page.waitForTimeout(80);
      const report = await page.evaluate(() => {
        const view = document.querySelector("[data-shell-view='settings']");
        const pageEl = view?.querySelector(".settings-page");
        const pane = view?.querySelector(".settings-hub-pane");
        const hub = pane?.querySelector(".hub-section");
        if (!view || !pageEl || !pane || !hub) return { error: "missing settings structure" };
        view.scrollTop = view.scrollHeight;
        const paneStyle = getComputedStyle(pane);
        const viewStyle = getComputedStyle(view);
        const viewRect = view.getBoundingClientRect();
        const pageRect = pageEl.getBoundingClientRect();
        const paneRect = pane.getBoundingClientRect();
        const paddingRight = Number.parseFloat(viewStyle.paddingRight) || 0;
        const blocks = [...hub.children].filter((el) => el.getBoundingClientRect().height > 0);
        const last = blocks.at(-1);
        const lastRect = last?.getBoundingClientRect();
        return {
          paneMaxHeight: paneStyle.maxHeight,
          paneOverflowY: paneStyle.overflowY,
          pageWidth: pageRect.width,
          paneWidth: paneRect.width,
          paneRightGap: viewRect.right - paneRect.right,
          paddingRight,
          viewOverflow: view.scrollWidth - view.clientWidth,
          pageOverflow: pageEl.scrollWidth - pageEl.clientWidth,
          paneOverflow: pane.scrollWidth - pane.clientWidth,
          hubOverflow: hub.scrollWidth - hub.clientWidth,
          scrollable: view.scrollHeight > view.clientHeight,
          lastBottom: lastRect ? lastRect.bottom : 0,
          viewBottom: viewRect.bottom,
          viewScrolledToEnd: view.scrollTop + view.clientHeight >= view.scrollHeight - 2,
        };
      });
      const label = `${viewport.name} ${section}`;
      expect(report.error, `${label}: ${report.error}`).toBeUndefined();
      expect(report.paneMaxHeight, `${label}: pane must not be a 68vh modal box`).toBe("none");
      expect(report.paneOverflowY, `${label}: pane must not nest a scroll container`).toBe("visible");
      expect(report.paneWidth, `${label}: right pane too narrow`).toBeGreaterThanOrEqual(report.pageWidth - 260);
      expect(report.pageOverflow, `${label}: page horizontal overflow`).toBeLessThanOrEqual(0);
      expect(report.paneOverflow, `${label}: pane horizontal overflow`).toBeLessThanOrEqual(0);
      expect(report.hubOverflow, `${label}: hub horizontal overflow`).toBeLessThanOrEqual(0);
      expect(report.viewOverflow, `${label}: settings view horizontal overflow`).toBeLessThanOrEqual(0);
      expect(report.paneRightGap - report.paddingRight, `${label}: dead right gutter`).toBeLessThanOrEqual(24);
      expect(report.viewScrolledToEnd, `${label}: view did not reach scroll end`).toBe(true);
      expect(report.lastBottom, `${label}: bottom card clipped`).toBeLessThanOrEqual(report.viewBottom + 1);
    }
  });

  test(`v1.0.4 top-level views align to the same measure at ${viewport.name}`, async ({ page }) => {
    await page.setViewportSize({ width: viewport.width, height: viewport.height });
    await open(page);
    const tabs = [
      ["models", "models"],
      ["mcp", "mcp"],
      ["plugins", "plugins"],
      ["automations", "schedules"],
      ["memory", "memory"],
    ];
    for (const [viewName, tab] of tabs) {
      await page.click(`#side-tabs [data-tab='${tab}']`);
      await page.waitForTimeout(150);
      const report = await page.evaluate((name) => {
        const view = document.querySelector(`[data-shell-view='${name}']`);
        const pageEl = view?.querySelector(`.${name === "memory" ? "memory-page" : "settings-page"}`);
        if (!view || !pageEl) return { error: `missing ${name} page` };
        const vRect = view.getBoundingClientRect();
        const pRect = pageEl.getBoundingClientRect();
        const paddingRight = Number.parseFloat(getComputedStyle(view).paddingRight) || 0;
        return {
          overflow: view.scrollWidth - view.clientWidth,
          pageOverflow: pageEl.scrollWidth - pageEl.clientWidth,
          rightGap: vRect.right - pRect.right - paddingRight,
          width: pRect.width,
          viewWidth: vRect.width,
        };
      }, viewName);
      expect(report.error, `${viewName}: ${report.error}`).toBeUndefined();
      expect(report.overflow, `${viewName}: view horizontal overflow`).toBeLessThanOrEqual(0);
      expect(report.pageOverflow, `${viewName}: page horizontal overflow`).toBeLessThanOrEqual(0);
      expect(Math.abs(report.rightGap), `${viewName}: page does not fill content width`).toBeLessThanOrEqual(12);
      expect(report.width, `${viewName}: page too narrow`).toBeGreaterThanOrEqual(report.viewWidth - 120);
    }
  });
}

test("v1.0.4 long prompt and code block never overflow the chat card", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  await open(page, "longprompt", true);
  await expect(page.locator("#chat .message.user")).toBeVisible();
  await expect(page.locator("#chat .message.assistant")).toBeVisible();
  const report = await page.evaluate(() => {
    const chat = document.querySelector("#chat");
    const inner = document.querySelector(".chat-inner");
    const bodies = [...document.querySelectorAll(".message-body")];
    const pres = [...document.querySelectorAll(".message-body pre")];
    return {
      chatOverflow: chat ? chat.scrollWidth - chat.clientWidth : -1,
      innerWidth: inner?.getBoundingClientRect().width ?? 0,
      bodyOverflow: bodies.map((body) => body.scrollWidth - body.clientWidth),
      bodyBeyond: bodies.map((body) => body.getBoundingClientRect().right - (inner?.getBoundingClientRect().right ?? Infinity)),
      preOverflow: pres.map((pre) => pre.scrollWidth - pre.clientWidth),
    };
  });
  expect(report.chatOverflow, "#chat must not scroll horizontally").toBeLessThanOrEqual(0);
  for (const overflow of report.bodyOverflow) expect(overflow).toBeLessThanOrEqual(0);
  for (const beyond of report.bodyBeyond) expect(beyond).toBeLessThanOrEqual(1);
  expect(report.preOverflow.length).toBeGreaterThan(0);
  for (const overflow of report.preOverflow) expect(overflow, "code block wraps instead of clipping").toBeLessThanOrEqual(0);
});

test("v1.0.4 max_steps_reached pauses cleanly and Continue resumes with a fresh turn", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  await open(page, "pause", true);
  const card = page.locator(".pause-card");
  await expect(card).toBeVisible();
  await expect(card).toContainText("Paused at the step limit");
  await expect(card).toContainText("64");
  await expect(page.locator(".error-card")).toHaveCount(0);
  const button = card.locator("[data-action='continue-turn']");
  await expect(button).toBeVisible();
  await button.click();
  await expect.poll(() => page.evaluate(() => window.__FCODE_PROMPT_POSTS.length)).toBe(1);
  const posted = await page.evaluate(() => window.__FCODE_PROMPT_POSTS.at(-1));
  expect(posted.text).toContain("Continue from where you paused");
  await expect(page.locator(".error-card")).toHaveCount(0);
});

test("v1.0.4 failed prompt renders one structured error card with collapsed details", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  await open(page, "prompt-error", true);
  await page.locator("#prompt").fill("Trigger the provider failure fixture.");
  await page.click("#send");
  const card = page.locator(".error-card");
  await expect(card).toHaveCount(1);
  await expect(card.locator(".error-card-message")).toContainText("temporarily unavailable");
  await expect(card.locator(".error-card-message")).not.toContainText("{");
  const details = card.locator("details.error-details");
  await expect(details).toHaveCount(1);
  await expect(details).not.toHaveAttribute("open", "");
  await details.locator("summary").click();
  await expect(details.locator("pre")).toContainText("backend");
  await expect(page.locator(".message.error")).toHaveCount(1);
});

test("v1.0.4 About uses the canonical square brand mark, wordmark, and real commit", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await open(page);
  await openAbout(page);
  await expect(page.locator(".about-badge")).toHaveCount(0);
  const mark = page.locator(".about-brand-mark [data-brand='product-mark']");
  await expect(mark).toBeVisible();
  await expect(page.locator(".about-brand-mark [data-brand='product-mark']")).toHaveCSS("object-fit", "contain");
  const metrics = await mark.evaluate((img) => {
    const rect = img.getBoundingClientRect();
    return {
      naturalWidth: img.naturalWidth,
      naturalHeight: img.naturalHeight,
      width: rect.width,
      height: rect.height,
      text: img.parentElement?.textContent?.trim() ?? "",
    };
  });
  expect(metrics.naturalWidth).toBeGreaterThan(0);
  expect(metrics.naturalWidth).toBe(metrics.naturalHeight);
  expect(metrics.width / metrics.height).toBeGreaterThanOrEqual(0.95);
  expect(metrics.width / metrics.height).toBeLessThanOrEqual(1.05);
  expect(metrics.text).toBe("");
  const stackCounts = await page.evaluate(() =>
    [...document.querySelectorAll(".brand-mark-stack")].map((stack) =>
      [...stack.querySelectorAll("img")].filter((img) => img.checkVisibility({ checkVisibilityCSS: true })).length,
    ),
  );
  expect(stackCounts.length).toBeGreaterThan(0);
  expect(stackCounts, "each brand stack must show exactly one theme mark").toEqual(stackCounts.map(() => 1));
  await expect(page.locator(".about-wordmark .wordmark-formal")).toHaveText("fcode");
  await expect(page.locator(".about-wordmark .wordmark-playful")).toHaveText("f*ckcode");
  const pane = page.locator("[data-shell-view='settings'] .settings-hub-pane");
  await expect(pane.locator(".license-badge")).toHaveText("AGPL-3.0-or-later");
  await expect(pane.locator(".about-facts")).toContainText("a1b2c3d");
  const commitText = await pane.locator(".about-facts > div", { hasText: "Commit" }).locator("code").innerText();
  expect(commitText).not.toMatch(/^(dev|unknown)$/i);
  expect(commitText).toMatch(/^[0-9a-f]{7,40}$/);
  const externalLinks = pane.locator(".about-link-grid a[data-external-link]");
  expect(await externalLinks.count()).toBeGreaterThanOrEqual(4);
  for (const link of await externalLinks.all()) {
    await expect(link.locator(".external-icon")).toHaveText("↗");
  }
  await expect(pane.locator(".about-link-grid a", { hasText: "License" })).toHaveAttribute("href", /LICENSE/);
});

test("v1.0.4 every brand mark image keeps a square aspect ratio and onboarding has the real mark", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await open(page, "onboarding");
  await expect(page.locator(".onboarding-brand-mark")).toBeVisible();
  const layout = await page.evaluate(() => {
    const stepper = document.querySelector(".onboarding-stepper")?.getBoundingClientRect();
    const header = document.querySelector(".onboarding-header")?.getBoundingClientRect();
    const card = document.querySelector(".onboarding-card")?.getBoundingClientRect();
    return {
      stepperBottom: stepper?.bottom ?? 0,
      headerTop: header?.top ?? 0,
      cardTop: card?.top ?? 0,
      cardBottom: card?.bottom ?? 0,
      viewportHeight: window.innerHeight,
    };
  });
  expect(layout.cardTop).toBeGreaterThanOrEqual(0);
  expect(layout.cardBottom).toBeLessThanOrEqual(layout.viewportHeight + 1);
  expect(layout.headerTop).toBeGreaterThanOrEqual(layout.cardTop);
  expect(layout.stepperBottom).toBeLessThanOrEqual(layout.headerTop + 1);
  const images = await page.evaluate(() => {
    return [...document.querySelectorAll(".onboarding-brand-mark [data-brand*='mark'], #brand-lockup [data-brand*='mark']")]
      .filter((img) => img.checkVisibility({ checkVisibilityCSS: true }))
      .map((img) => {
        const rect = img.getBoundingClientRect();
        return {
          src: img.getAttribute("src"),
          naturalWidth: img.naturalWidth,
          naturalHeight: img.naturalHeight,
          aspect: rect.height ? rect.width / rect.height : 0,
          width: rect.width,
          height: rect.height,
        };
      });
  });
  expect(images.length).toBeGreaterThanOrEqual(2);
  for (const image of images) {
    expect(image.naturalWidth, `${image.src} failed to load`).toBeGreaterThan(0);
    expect(image.naturalWidth, `${image.src} is not square`).toBe(image.naturalHeight);
    expect(image.aspect, `${image.src} distorted`).toBeGreaterThanOrEqual(0.95);
    expect(image.aspect, `${image.src} distorted`).toBeLessThanOrEqual(1.05);
    expect(image.width).toBeGreaterThanOrEqual(16);
    expect(image.height).toBeGreaterThanOrEqual(16);
  }
});

test("v1.0.4 polling keeps the hovered project row DOM stable", async ({ page }) => {
  await page.setViewportSize({ width: 1120, height: 760 });
  await open(page, "wsl", true);
  const node = page.locator("#project-tree [data-project-node*='fcode-dev']");
  await expect(node).toBeVisible();
  await node.hover();
  const action = node.locator("[data-project-new-session]");
  await expect(action).toBeVisible();
  await page.evaluate(() => {
    window.__v104Node = document.querySelector("#project-tree [data-project-node*='fcode-dev']");
    window.__v104Action = document.querySelector("#project-tree [data-project-node*='fcode-dev'] [data-project-new-session]");
  });

  // A live event re-renders the chat and chrome while the pointer stays on the
  // row. The project tree must keep its DOM nodes rather than replacing innerHTML.
  await page.evaluate((sessionId) => {
    window.__fcodeMock.pushEvent(sessionId, {
      type: "assistant_message",
      data: { text: "Stable project tree poll check", model: "mock-provider/mock-model-fast" },
    });
  }, SESSION_ID);
  await expect(page.locator("#chat")).toContainText("Stable project tree poll check", { timeout: 6000 });
  const stable = await page.evaluate(() => {
    const currentNode = document.querySelector("#project-tree [data-project-node*='fcode-dev']");
    const currentAction = document.querySelector("#project-tree [data-project-node*='fcode-dev'] [data-project-new-session]");
    return {
      sameNode: currentNode === window.__v104Node,
      sameAction: currentAction === window.__v104Action,
    };
  });
  expect(stable.sameNode, "polling replaced the project row node").toBe(true);
  expect(stable.sameAction, "polling replaced the project row action node").toBe(true);
  const box = await action.boundingBox();
  expect(box, "hovered project action lost its box").not.toBeNull();
  expect(box?.width ?? 0).toBeGreaterThanOrEqual(24);
  expect(box?.height ?? 0).toBeGreaterThanOrEqual(24);
});
