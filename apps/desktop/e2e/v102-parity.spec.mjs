// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Focused Playwright coverage for v1.0.2 desktop parity: context menus,
// hover actions, navigation sync, localization, @ file mentions, wordmark
// reveal, and unified form typography. Deterministic browser mock.

import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

const SESSION_ID = "019b0000-0000-7000-8000-000000000001";
const SESSION_2 = "019b0000-0000-7000-8000-000000000002";

test.use({ viewport: { width: 1440, height: 900 } });

async function open(page, scenario = "chat", session = true) {
  await page.addInitScript(mockDaemon);
  const query = new URLSearchParams({ scenario });
  if (session) query.set("session", SESSION_ID);
  await page.goto(`/?${query.toString()}`, { waitUntil: "networkidle" });
}

async function expectMenuInViewport(page) {
  const menu = page.locator("#fcode-context-menu");
  await expect(menu).toBeVisible();
  const box = await menu.boundingBox();
  const viewport = page.viewportSize();
  expect(box).not.toBeNull();
  expect(box.x).toBeGreaterThanOrEqual(8);
  expect(box.y).toBeGreaterThanOrEqual(8);
  expect(box.x + box.width).toBeLessThanOrEqual(viewport.width - 8 + 1);
  expect(box.y + box.height).toBeLessThanOrEqual(viewport.height - 8 + 1);
  await expect(menu).toHaveAttribute("role", "menu");
}

test("WebView browser menu is suppressed and project context menu is fully wired", async ({ page }) => {
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await open(page, "chat", true);
  const project = page.locator("#project-tree [data-tree-project='/workspace/fcode']");
  await expect(project).toBeVisible();

  const prevented = await page.evaluate(() => {
    const target = document.querySelector("#project-tree [data-tree-project='/workspace/fcode']");
    let prevented = false;
    const listener = (event) => { prevented = event.defaultPrevented; };
    document.addEventListener("contextmenu", listener);
    target.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: 120, clientY: 120 }));
    document.removeEventListener("contextmenu", listener);
    return prevented;
  });
  expect(prevented, "global contextmenu default must be prevented").toBe(true);
  await expectMenuInViewport(page);
  const menu = page.locator("#fcode-context-menu");
  await expect(menu.locator("[data-context-item='new-session']")).toContainText("New session");
  await expect(menu.locator("[data-context-item='open-folder']")).toContainText("Open folder");
  await expect(menu.locator("[data-context-item='open-terminal']")).toContainText("Open terminal");
  await expect(menu.locator("[data-context-item='copy-path']")).toContainText("Copy project path");
  await expect(menu.locator("[data-context-item='switch-environment']")).toContainText("Switch environment");
  await expect(menu.locator("[data-context-item='inspect-repos']")).toContainText("Inspect git repos");
  await expect(menu.locator("[data-context-item='refresh']")).toContainText("Refresh project");
  await expect(menu.locator("[data-context-item='remove-from-list']")).toContainText("Remove from workspace list");

  // Keyboard navigation moves focus between enabled items, Escape closes.
  await expect(menu.locator("[data-context-item='new-session']")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menu.locator("[data-context-item='open-folder']")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();

  // Click ⋯ reveals the same menu; copy path writes to clipboard.
  await project.hover();
  await page.click("#project-tree [data-project-menu='/workspace/fcode']");
  await expectMenuInViewport(page);
  await page.click("#fcode-context-menu [data-context-item='copy-path']");
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe("/workspace/fcode");
  await expect(page.locator("#toast")).toContainText("Project path copied");

  // Open folder and terminal reuse the host opener bridge with clean preview feedback.
  await project.hover();
  await page.click("#project-tree [data-project-menu='/workspace/fcode']");
  await page.click("#fcode-context-menu [data-context-item='open-folder']");
  await expect(page.locator("#toast")).toContainText("Opened /workspace/fcode");
  await project.hover();
  await page.click("#project-tree [data-project-menu='/workspace/fcode']");
  await page.click("#fcode-context-menu [data-context-item='open-terminal']");
  await expect(page.locator("#toast")).toContainText("Opened /workspace/fcode");

  // Switch environment and inspect repos open the existing pickers.
  await project.hover();
  await page.click("#project-tree [data-project-menu='/workspace/fcode']");
  await page.click("#fcode-context-menu [data-context-item='switch-environment']");
  await expect(page.locator("#env-menu")).toBeVisible();
  await page.keyboard.press("Escape");
  await project.hover();
  await page.click("#project-tree [data-project-menu='/workspace/fcode']");
  await page.click("#fcode-context-menu [data-context-item='inspect-repos']");
  await expect(page.locator("#repo-menu")).toBeVisible();
  await page.keyboard.press("Escape");

  // Refresh then remove from the workspace list (non-destructive).
  await project.hover();
  await page.click("#project-tree [data-project-menu='/workspace/fcode']");
  await page.click("#fcode-context-menu [data-context-item='refresh']");
  await expect(page.locator("#toast")).toContainText("Project refreshed");
  await project.hover();
  await page.click("#project-tree [data-project-menu='/workspace/fcode']");
  await page.click("#fcode-context-menu [data-context-item='remove-from-list']");
  await expect(page.locator("#toast")).toContainText("Removed fcode from the workspace list");
  await expect(page.locator("#project-tree [data-project-node='/workspace/fcode']")).toHaveCount(0);

  // Shift+F10 opens the menu from the keyboard on a focused project row.
  await open(page, "chat", true);
  await page.locator("#project-tree [data-tree-project='/workspace/fcode']").focus();
  await page.keyboard.press("Shift+F10");
  await expectMenuInViewport(page);
  await page.keyboard.press("Escape");
});

test("project hover + button starts a new session in that project and badges never collide", async ({ page }) => {
  await open(page, "multiproject", true);
  const other = page.locator("#project-tree [data-project-node='/workspace/Websites/Memoryze']");
  await expect(other).toBeVisible();
  await other.hover();
  const newButton = other.locator("[data-project-new-session]");
  await expect(newButton).toBeVisible();
  const title = await newButton.getAttribute("title");
  expect(title).toContain("Memoryze");
  await expect(other.locator("[data-project-menu]")).toBeVisible();
  await newButton.click();
  await expect(page.locator("#deck-workspace-name")).toHaveText("Memoryze");
  await expect(page.locator("#session-id")).toContainText("draft");
  await expect(page.locator("[data-shell-view='chat']")).toBeVisible();
  await expect(page.locator("#side-tabs [data-tab='sessions']")).toHaveClass(/active/);
});

test("WSL environment badge renders in full without truncation or hover-action collisions", async ({ page }) => {
  await page.setViewportSize({ width: 1120, height: 760 });
  await open(page, "wsl", true);
  const node = page.locator("#project-tree [data-project-node*='fcode-dev']");
  await expect(node).toBeVisible();
  const badge = node.locator(".env-badge");
  await expect(badge).toHaveText("WSL · fcode-dev");
  const report = await node.evaluate((element) => {
    const badgeEl = element.querySelector(".env-badge");
    const countEl = element.querySelector(".tree-count");
    const head = element.querySelector(".project-node-head");
    const rect = (el) => el.getBoundingClientRect();
    return {
      badgeClipped: badgeEl.scrollWidth > badgeEl.clientWidth + 1,
      countClipped: countEl.scrollWidth > countEl.clientWidth + 1,
      badge: rect(badgeEl).toJSON(),
      count: rect(countEl).toJSON(),
      head: rect(head).toJSON(),
    };
  });
  expect(report.badgeClipped).toBe(false);
  expect(report.countClipped).toBe(false);
  expect(report.badge.right).toBeLessThanOrEqual(report.count.left + 1);
  expect(report.count.right).toBeLessThanOrEqual(report.head.right + 1);
  await node.hover();
  const actionBox = await node.locator("[data-project-new-session]").boundingBox();
  expect(actionBox.width).toBeGreaterThanOrEqual(24);
  expect(actionBox.height).toBeGreaterThanOrEqual(24);
  const afterHover = await node.evaluate((element) => {
    const badgeEl = element.querySelector(".env-badge");
    const countEl = element.querySelector(".tree-count");
    const actions = element.querySelector(".project-row-actions");
    const head = element.querySelector(".project-node-head");
    const rect = (el) => el.getBoundingClientRect();
    return {
      badge: rect(badgeEl).toJSON(),
      count: rect(countEl).toJSON(),
      actions: rect(actions).toJSON(),
      head: rect(head).toJSON(),
      badgeClipped: badgeEl.scrollWidth > badgeEl.clientWidth + 1,
    };
  });
  expect(afterHover.badgeClipped).toBe(false);
  // Hover must never shift row geometry; the action slot is permanently reserved.
  expect(afterHover.badge.left).toBeCloseTo(report.badge.left, 1);
  expect(afterHover.count.left).toBeCloseTo(report.count.left, 1);
  expect(afterHover.head.left).toBeCloseTo(report.head.left, 1);
  expect(afterHover.head.width).toBeCloseTo(report.head.width, 1);
  expect(afterHover.actions.left).toBeGreaterThanOrEqual(afterHover.badge.right - 1);
  const rowBox = await node.locator(".project-row").boundingBox();
  expect(afterHover.actions.right).toBeLessThanOrEqual((rowBox?.x ?? 0) + (rowBox?.width ?? 0) + 1);
});

test("project hover actions stay strictly inside the row pill and sidebar border", async ({ page }) => {
  await page.setViewportSize({ width: 1120, height: 760 });
  await open(page, "wsl", true);
  const node = page.locator("#project-tree [data-project-node*='fcode-dev']");
  await expect(node).toBeVisible();
  await expect(node.locator(".env-badge")).toHaveText("WSL · fcode-dev");
  await node.hover();
  await expect(node.locator("[data-project-new-session]")).toBeVisible();
  await expect(node.locator("[data-project-menu]")).toBeVisible();
  const geometry = await node.evaluate((element) => {
    const rect = (el) => el.getBoundingClientRect();
    const row = element.querySelector(".project-row");
    const plus = element.querySelector("[data-project-new-session]");
    const more = element.querySelector("[data-project-menu]");
    const sidebar = document.querySelector("#sidebar");
    return {
      row: rect(row).toJSON(),
      plus: rect(plus).toJSON(),
      more: rect(more).toJSON(),
      sidebar: rect(sidebar).toJSON(),
      overflowX: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    };
  });
  expect(geometry.plus.right).toBeLessThanOrEqual(geometry.row.right + 1);
  expect(geometry.more.right).toBeLessThanOrEqual(geometry.row.right + 1);
  expect(geometry.more.right).toBeLessThanOrEqual(geometry.sidebar.right - 4 + 1);
  expect(geometry.row.right).toBeLessThanOrEqual(geometry.sidebar.right - 4 + 1);
  expect(geometry.overflowX).toBeLessThanOrEqual(0);
});

test("first click opens every floating picker fully inside the viewport bounds", async ({ page }) => {
  await page.setViewportSize({ width: 1120, height: 760 });
  const pickers = [
    { selector: "#model-button", surface: "#model-menu", label: "model-menu" },
    { selector: "#environment-pill", surface: "#env-menu", label: "env-menu" },
    { selector: "#permission-pill", surface: "#mode-menu", label: "mode-menu" },
    { selector: "#deck-branch", surface: "#repo-menu", label: "repo-menu" },
  ];
  for (const picker of pickers) {
    await open(page, "multirepo", true);
    await page.click(picker.selector);
    const surface = page.locator(picker.surface);
    await expect(surface, `${picker.label} visible on first click`).toBeVisible();
    const rect = await surface.evaluate((node) => {
      const r = node.getBoundingClientRect();
      return {
        left: r.left,
        right: r.right,
        top: r.top,
        bottom: r.bottom,
        innerWidth: window.innerWidth,
        innerHeight: window.innerHeight,
        visibility: getComputedStyle(node).visibility,
      };
    });
    expect(rect.visibility, `${picker.label} revealed only after clamp`).toBe("visible");
    expect(rect.left, `${picker.label} left >= 8`).toBeGreaterThanOrEqual(8 - 1);
    expect(rect.top, `${picker.label} top >= 8`).toBeGreaterThanOrEqual(8 - 1);
    expect(rect.right, `${picker.label} right <= innerWidth - 8`).toBeLessThanOrEqual(rect.innerWidth - 8 + 1);
    expect(rect.bottom, `${picker.label} bottom <= innerHeight - 8`).toBeLessThanOrEqual(rect.innerHeight - 8 + 1);
  }

  await open(page, "multirepo", true);
  await page.locator("#project-tree [data-tree-project='/workspace/fcode']").click({ button: "right" });
  await expectMenuInViewport(page);
});

test("mention picker scrolls with wheel and ArrowDown through more than 15 git files", async ({ page }) => {
  await open(page, "slow", false);
  const prompt = page.locator("#prompt");
  await prompt.click();
  await prompt.type("@");
  const menu = page.locator("#mention-menu");
  await expect(menu).toBeVisible();
  await expect(menu.locator("[data-mention-file]")).toHaveCount(30);
  const metrics = await menu.evaluate((el) => {
    const style = getComputedStyle(el);
    return {
      clientHeight: el.clientHeight,
      scrollHeight: el.scrollHeight,
      maxHeight: Number.parseFloat(style.maxHeight || "0"),
      overflowY: style.overflowY,
    };
  });
  expect(metrics.scrollHeight).toBeGreaterThan(metrics.clientHeight);
  expect(metrics.maxHeight).toBeGreaterThan(120);
  expect(metrics.maxHeight).toBeLessThanOrEqual(320);
  expect(metrics.overflowY).toBe("auto");

  await menu.hover();
  await page.mouse.wheel(0, 240);
  await expect.poll(() => menu.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);

  await menu.evaluate((el) => { el.scrollTop = 0; });
  await prompt.focus();
  for (let index = 0; index < 16; index += 1) {
    await page.keyboard.press("ArrowDown");
  }
  const active = await menu.evaluate((el) => {
    const activeItem = el.querySelector(".mention-item.active");
    const r = activeItem.getBoundingClientRect();
    const m = el.getBoundingClientRect();
    return { top: r.top, bottom: r.bottom, menuTop: m.top, menuBottom: m.bottom, scrollTop: el.scrollTop };
  });
  expect(active.scrollTop).toBeGreaterThan(0);
  expect(active.top).toBeGreaterThanOrEqual(active.menuTop - 1);
  expect(active.bottom).toBeLessThanOrEqual(active.menuBottom + 1);
});

test("top-right update pill surfaces available release, localizes, and stages verified update", async ({ page }) => {
  await open(page, "update", true);
  const pill = page.locator("#update-pill");
  await expect(pill).toBeVisible();
  await expect(pill).toContainText("Update to v1.5.0");
  await expect(pill).toHaveAttribute("aria-label", "Update to v1.5.0");
  expect(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)).toBeLessThanOrEqual(0);
  const box = await pill.boundingBox();
  const viewport = page.viewportSize();
  expect(box).not.toBeNull();
  expect(box.x + box.width).toBeLessThanOrEqual(viewport.width - 8);

  await page.click("#side-tabs [data-tab='settings']");
  await page.locator("[data-set-locale='tr']").click();
  await page.click("#side-tabs [data-tab='sessions']");
  await expect(pill).toBeVisible();
  await expect(pill).toContainText("v1.5.0 sürümüne güncelle");
  await pill.click();
  await expect(page.locator("#toast")).toContainText("sha256 verified");
  await expect(pill).toContainText("Güncellemek için yeniden başlat");
  expect(await page.evaluate(() => Number(window.__FCODE_UPDATE_APPLIES ?? 0))).toBeGreaterThanOrEqual(1);
});

test("session context menu supports rename, copy, fork, export, and safe delete", async ({ page }) => {
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await open(page, "chat", true);
  const row = page.locator(`[data-session-node='${SESSION_ID}']`);
  await expect(row).toBeVisible();
  await row.hover();
  await expect(row.locator("[data-session-rename]")).toBeVisible();
  await expect(row.locator("[data-session-menu]")).toBeVisible();
  await row.click({ button: "right" });
  await expectMenuInViewport(page);
  const menu = page.locator("#fcode-context-menu");
  await expect(menu.locator("[data-context-item='rename']")).toContainText("Rename session");
  await expect(menu.locator("[data-context-item='fork']")).toContainText("Duplicate / fork session");
  await expect(menu.locator("[data-context-item='copy-id']")).toContainText("Copy session ID");
  await expect(menu.locator("[data-context-item='copy-resume']")).toContainText("Copy resume command");
  await expect(menu.locator("[data-context-item='export']")).toContainText("Export transcript");
  await expect(menu.locator("[data-context-item='delete']")).toContainText("Delete session");

  await page.click("#fcode-context-menu [data-context-item='copy-id']");
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(SESSION_ID);
  await row.click({ button: "right" });
  await page.click("#fcode-context-menu [data-context-item='copy-resume']");
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(`fcode --resume ${SESSION_ID}`);

  await row.click({ button: "right" });
  await page.click("#fcode-context-menu [data-context-item='rename']");
  await expect(page.locator("#rename-session-input")).toBeVisible();
  await page.click("#modal-card [data-close-modal]");

  // Fork creates a new active session from the journal.
  await row.click({ button: "right" });
  await page.click("#fcode-context-menu [data-context-item='fork']");
  await expect(page.locator("#toast")).toContainText("Session forked");
  await expect(page.locator("#project-tree")).toContainText("branch");

  // Export triggers a Markdown download.
  const downloadPromise = page.waitForEvent("download");
  await row.click({ button: "right" });
  await page.click("#fcode-context-menu [data-context-item='export']");
  const download = await downloadPromise;
  expect(download.suggestedFilename()).toMatch(/^fcode-session-[0-9a-f-]+\.md$/);

  // Delete requires confirmation and removes only the journal entry.
  const second = page.locator(`[data-session-node='${SESSION_2}']`);
  await second.click({ button: "right" });
  await page.click("#fcode-context-menu [data-context-item='delete']");
  await expect(page.locator("#modal-card")).toContainText("does not touch files on disk");
  await page.click("#modal-card [data-confirm-modal]");
  await expect(page.locator("#toast")).toContainText("Session deleted");
  await expect(page.locator(`[data-session-node='${SESSION_2}']`)).toHaveCount(0);
});

test("chat message, code block, selection, and text-editing context menus work", async ({ page }) => {
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await open(page, "markdown", true);
  const userMessage = page.locator(".message.user").first();
  await userMessage.click({ button: "right" });
  await expectMenuInViewport(page);
  const menu = page.locator("#fcode-context-menu");
  await expect(menu.locator("[data-context-item='copy-message']")).toContainText("Copy message");
  await expect(menu.locator("[data-context-item='edit-resend']")).toContainText("Edit & resend");
  await expect(menu.locator("[data-context-item='fork-here']")).toContainText("Fork from here");
  const userText = (await userMessage.locator(".message-body").innerText()).trim();
  await page.click("#fcode-context-menu [data-context-item='copy-message']");
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(userText);

  await userMessage.click({ button: "right" });
  await page.click("#fcode-context-menu [data-context-item='edit-resend']");
  await expect(page.locator("#prompt")).toHaveValue(userText);

  const codeBlock = page.locator(".message.assistant pre").first();
  await codeBlock.click({ button: "right" });
  await expectMenuInViewport(page);
  await expect(page.locator("#fcode-context-menu [data-context-item='copy-code']")).toBeVisible();
  await page.click("#fcode-context-menu [data-context-item='copy-code']");
  const copiedCode = await page.evaluate(() => navigator.clipboard.readText());
  expect(copiedCode).toContain("const verified = true;");

  // Selection context menu offers Copy as Markdown.
  const selected = await page.evaluate(() => {
    const paragraph = document.querySelector(".message.assistant .message-body");
    const range = document.createRange();
    range.selectNodeContents(paragraph);
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
    const rect = paragraph.getBoundingClientRect();
    paragraph.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: rect.left + 4, clientY: rect.top + 4 }));
    return selection.toString();
  });
  expect(selected.length).toBeGreaterThan(4);
  await expectMenuInViewport(page);
  await expect(page.locator("#fcode-context-menu [data-context-item='copy-markdown']")).toContainText("Copy as Markdown");
  await page.click("#fcode-context-menu [data-context-item='copy-markdown']");
  const copiedMarkdown = await page.evaluate(() => navigator.clipboard.readText());
  expect(copiedMarkdown.length).toBeGreaterThan(4);

  // Text inputs keep Cut/Copy/Paste/Select all in our localized menu.
  const prompt = page.locator("#prompt");
  await prompt.fill("merge conflict helper");
  await prompt.click({ button: "right" });
  await expectMenuInViewport(page);
  const editMenu = page.locator("#fcode-context-menu");
  await expect(editMenu.locator("[data-context-item='cut']")).toContainText("Cut");
  await expect(editMenu.locator("[data-context-item='copy']")).toContainText("Copy");
  await expect(editMenu.locator("[data-context-item='paste']")).toContainText("Paste");
  await expect(editMenu.locator("[data-context-item='select-all']")).toContainText("Select all");
  await page.click("#fcode-context-menu [data-context-item='select-all']");
  const selectionRange = await prompt.evaluate((el) => [el.selectionStart, el.selectionEnd, el.value.length]);
  expect(selectionRange[0]).toBe(0);
  expect(selectionRange[1]).toBe(selectionRange[2]);
});

test("navigation from every non-session view returns to chat with synced sidebar highlight", async ({ page }) => {
  await open(page, "chat", true);
  const pages = [
    ["[data-tab='schedules']", "automations"],
    ["[data-tab='mcp']", "mcp"],
    ["[data-tab='plugins']", "plugins"],
    ["[data-tab='models']", "models"],
    ["[data-tab='memory']", "memory"],
    ["[data-tab='settings']", "settings"],
  ];
  for (const [selector, view] of pages) {
    const tab = page.locator(`#side-tabs ${selector}`);
    await tab.click();
    await expect(page.locator(`[data-shell-view='${view}']`)).toBeVisible();
    await expect(tab).toHaveClass(/active/);
    // Session click must leave the page and sync the Sessions highlight.
    await page.locator("#project-tree [data-tree-session]").first().click();
    await expect(page.locator("[data-shell-view='chat']")).toBeVisible();
    await expect(page.locator("[data-shell-view='chat']")).not.toHaveAttribute("hidden", "");
    await expect(page.locator(`[data-shell-view='${view}']`)).toBeHidden();
    await expect(page.locator("#side-tabs [data-tab='sessions']")).toHaveClass(/active/);
  }

  // Project click and + button also escape non-session pages.
  await page.click("#side-tabs [data-tab='schedules']");
  await expect(page.locator("[data-shell-view='automations']")).toBeVisible();
  await page.locator("#project-tree [data-tree-project='/workspace/fcode']").click();
  await expect(page.locator("[data-shell-view='chat']")).toBeVisible();
  await expect(page.locator("#side-tabs [data-tab='sessions']")).toHaveClass(/active/);

  await page.click("#side-tabs [data-tab='mcp']");
  await page.click("#new-session");
  await expect(page.locator("[data-shell-view='chat']")).toBeVisible();
  await expect(page.locator("#side-tabs [data-tab='sessions']")).toHaveClass(/active/);

  // Command palette Search from a non-session page switches cleanly to a session.
  await page.click("#side-tabs [data-tab='models']");
  await page.click("#side-tabs [data-action='search']");
  await expect(page.locator("#command-palette")).toBeVisible();
  await page.fill("#command-input", "session");
  await page.locator("#command-list [data-command-index]").first().click();
  await expect(page.locator("#command-palette")).toBeHidden();
  await expect(page.locator("[data-shell-view='chat']")).toBeVisible();
  await expect(page.locator("#side-tabs [data-tab='sessions']")).toHaveClass(/active/);
});

test("Turkish locale localizes the session badge and project environment badge", async ({ page }) => {
  await open(page, "wsl", true);
  await page.click("#side-tabs [data-tab='settings']");
  await page.locator("[data-set-locale='tr']").click();
  await page.locator("#project-tree [data-tree-session]").first().click();
  await expect(page.locator("[data-shell-view='chat']")).toBeVisible();
  const sessionId = page.locator("#session-id");
  await expect(sessionId).toContainText("oturum · ");
  await expect(sessionId).not.toContainText("session · ");
  const envBadge = page.locator("#project-tree [data-project-node*='fcode-dev'] .env-badge");
  await expect(envBadge).toHaveText("WSL · fcode-dev");
  const badgeMetrics = await envBadge.evaluate((el) => ({ clipped: el.scrollWidth > el.clientWidth + 1 }));
  expect(badgeMetrics.clipped).toBe(false);
  const text = await page.locator("body").innerText();
  expect(text).not.toContain("\u2014");
});

test("composer @ mentions use the git file index, fuzzy picker, chips, and send file context", async ({ page }) => {
  await open(page, "slow", false);
  const prompt = page.locator("#prompt");
  await prompt.click();
  await prompt.type("@");
  const menu = page.locator("#mention-menu");
  await expect(menu).toBeVisible();
  await expect(menu.locator("[data-mention-file]")).toHaveCount(30);
  await prompt.type("shcmps");
  await expect(menu.locator(".mention-item").first()).toHaveAttribute("data-mention-file", "apps/desktop/src/components/shell-composer.ts");
  await expect(menu.locator("mark").first()).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(prompt).toHaveValue("@apps/desktop/src/components/shell-composer.ts ");
  const chip = page.locator("#mention-chips [data-mention-chip]");
  await expect(chip).toBeVisible();
  await expect(chip).toContainText("@apps/desktop/src/components/shell-composer.ts");
  await prompt.type("explain this file");
  await page.click("#send");
  await expect.poll(() => page.evaluate(() => window.__FCODE_PROMPT_POSTS.length)).toBe(1);
  const posted = await page.evaluate(() => window.__FCODE_PROMPT_POSTS[0].text);
  expect(posted).toContain("explain this file");
  expect(posted).toContain("Referenced files (attached context):");
  expect(posted).toContain('<file path="apps/desktop/src/components/shell-composer.ts">');
  expect(posted).toContain("export const mentionMock = true;");
  await expect(page.locator("#prompt")).toHaveValue("");

  // Escape closes the picker without inserting text.
  await prompt.type("@read");
  await expect(menu).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
});

test("wordmark hover and click reveal f*ckcode with zero layout shift across all themes", async ({ page }) => {
  await open(page, "welcome", false);
  const wordmark = page.locator("#wordmark");
  await expect(wordmark).toBeVisible();
  await expect(wordmark.locator(".wordmark-formal")).toHaveText("fcode");
  await expect(wordmark.locator(".wordmark-playful")).toHaveText("f*ckcode");
  expect(await page.content()).not.toContain("f*ccode");
  const before = await wordmark.boundingBox();
  const scrollBefore = await page.evaluate(() => document.documentElement.scrollWidth);
  await wordmark.hover();
  await expect(wordmark.locator(".wordmark-playful")).toHaveCSS("opacity", "1");
  const hover = await wordmark.boundingBox();
  expect(Math.abs(hover.width - before.width)).toBeLessThanOrEqual(0.5);
  await wordmark.click();
  await expect(wordmark).toHaveAttribute("data-revealed", "true");
  const after = await wordmark.boundingBox();
  expect(Math.abs(after.width - before.width)).toBeLessThanOrEqual(0.5);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(scrollBefore);

  await page.emulateMedia({ reducedMotion: "reduce" });
  const duration = await page.locator(".wordmark-face").first().evaluate((el) => getComputedStyle(el).transitionDuration);
  expect(parseFloat(duration)).toBeLessThan(0.01);

  const themes = ["dark", "light", "tokyo-night", "catppuccin-mocha", "gruvbox-dark", "nord", "dracula", "solarized-light", "system"];
  for (const theme of themes) {
    await page.evaluate((value) => localStorage.setItem("fcode-theme", value), theme);
    await page.reload({ waitUntil: "networkidle" });
    const contrast = await page.evaluate(() => {
      const parse = (input) => {
        const match = /rgba?\(([^)]+)\)/.exec(input);
        const parts = match ? match[1].split(",").map((part) => Number.parseFloat(part)) : [0, 0, 0];
        return parts.slice(0, 3);
      };
      const luminance = ([r, g, b]) => {
        const channel = (value) => {
          const c = value / 255;
          return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
        };
        return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
      };
      const formal = document.querySelector(".wordmark-formal");
      const sidebar = document.querySelector("#sidebar");
      const fg = luminance(parse(getComputedStyle(formal).color));
      const bg = luminance(parse(getComputedStyle(sidebar).backgroundColor));
      const ratio = (Math.max(fg, bg) + 0.05) / (Math.min(fg, bg) + 0.05);
      return { ratio, revealed: document.querySelector("#wordmark")?.dataset.revealed ?? "" };
    });
    expect(contrast.ratio, `wordmark contrast in ${theme}`).toBeGreaterThanOrEqual(4.5);
  }
});

test("unified typography and modern form controls across every shell page", async ({ page }) => {
  await open(page, "visuals", false);
  const views = ["schedules", "mcp", "plugins", "models", "memory", "settings"];
  for (const tab of views) {
    await page.click(`#side-tabs [data-tab='${tab}']`);
    const report = await page.evaluate(() => {
      const root = document.querySelector("[data-shell-view]:not([hidden])");
      const bodyFont = getComputedStyle(document.body).fontFamily;
      const controls = [...root.querySelectorAll("input:not([type='checkbox']):not([type='radio']):not([type='hidden']), select, textarea")]
        .filter((el) => el.getBoundingClientRect().height > 0);
      const buttons = [...root.querySelectorAll("button.ghost-button, button.primary-button")]
        .filter((el) => el.getBoundingClientRect().height > 0);
      return {
        bodyFont,
        controls: controls.slice(0, 12).map((el) => ({
          tag: el.tagName,
          font: getComputedStyle(el).fontFamily,
          height: el.getBoundingClientRect().height,
          paddingLeft: Number.parseFloat(getComputedStyle(el).paddingLeft),
          radius: Number.parseFloat(getComputedStyle(el).borderTopLeftRadius),
          id: el.id,
        })),
        buttons: buttons.slice(0, 8).map((el) => ({
          height: el.getBoundingClientRect().height,
          radius: Number.parseFloat(getComputedStyle(el).borderTopLeftRadius),
        })),
        rootRect: root.getBoundingClientRect().toJSON(),
      };
    });
    expect(report.rootRect.left, `${tab}: page touches left edge`).toBeGreaterThanOrEqual(12);
    for (const control of report.controls) {
      const monoExpected = tab === "mcp" && ["mcp-env", "mcp-headers"].includes(control.id);
      if (monoExpected) {
        expect(control.font, `${tab} ${control.id} must use the mono stack`).not.toBe(report.bodyFont);
      } else {
        expect(control.font, `${tab} ${control.id || control.tag} font mismatch`).toBe(report.bodyFont);
      }
      expect(control.height, `${tab} ${control.id || control.tag} cramped control`).toBeGreaterThanOrEqual(30);
      expect(control.paddingLeft, `${tab} ${control.id || control.tag} padding`).toBeGreaterThanOrEqual(8);
      expect(control.radius, `${tab} ${control.id || control.tag} radius`).toBeGreaterThanOrEqual(6);
    }
    for (const button of report.buttons) {
      expect(button.height, `${tab} button height`).toBeGreaterThanOrEqual(28);
      expect(button.radius, `${tab} button radius`).toBeGreaterThanOrEqual(6);
    }
    if (tab === "schedules") {
      const headerHint = await page.locator(".automation-studio > .settings-row p").innerText();
      const placeholder = await page.locator("#automation-studio-input-page").getAttribute("placeholder");
      expect(headerHint.trim(), "automations subtitle duplicates placeholder").not.toBe(placeholder.trim());
    }
  }
});
