// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Focused Playwright coverage for the v1.0.2 UX parity work: session titles
// and rename, Models page redesign, simplified MCP + raw config, Plugins vs
// Skills separation, and Memory actions. Deterministic browser mock only.

import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

const SESSION_ID = "019b0000-0000-7000-8000-000000000001";

test.use({ viewport: { width: 1440, height: 900 } });

async function open(page, scenario = "welcome", session = false) {
  await page.addInitScript(mockDaemon);
  const query = new URLSearchParams({ scenario });
  if (session) query.set("session", SESSION_ID);
  await page.goto(`/?${query.toString()}`, { waitUntil: "networkidle" });
}

async function expectNoOverflow(page, label) {
  const overflow = await page.evaluate(() =>
    Math.max(
      document.documentElement.scrollWidth - document.documentElement.clientWidth,
      document.body.scrollWidth - document.body.clientWidth,
    ),
  );
  expect(overflow, `${label} horizontal overflow`).toBeLessThanOrEqual(0);
}

test("session title is prompt-based and renames from topbar and /rename", async ({ page }) => {
  await open(page, "chat", true);
  const title = page.locator("#session-title");
  await expect(title).toHaveText("Harden approvals");

  await title.click();
  const input = page.locator("#rename-session-input");
  await expect(input).toBeVisible();
  await input.fill("Approval hardening");
  await page.locator("#rename-session-form button[type='submit']").click();
  await expect(title).toHaveText("Approval hardening");

  const prompt = page.locator("#prompt");
  await prompt.fill("/rename Slash renamed title");
  await prompt.press("Enter");
  await expect(title).toHaveText("Slash renamed title");
  await expectNoOverflow(page, "chat after rename");
});

test("Models page has aligned toolbar, provider groups, single default and localized labels", async ({ page }) => {
  await open(page, "welcome");
  await page.click("#side-tabs [data-tab='models']");
  const view = page.locator("[data-shell-view='models']");
  await expect(view.locator("[data-models-search]")).toBeVisible();
  await expect(view.locator("[data-models-ready-only]")).toBeVisible();
  await expect(view.locator("[data-action='open-provider-wizard']")).toContainText("Connect Provider");
  await expect(view.locator("[data-models-count]")).toContainText("models");
  await expect(view.locator(".model-provider-group")).toHaveCount(1);
  await expect(view.locator(".model-row-name").filter({ hasText: "mock-model-pro" })).toBeVisible();
  // No duplicate default indicator in the active row.
  const activeRow = view.locator(".model-catalog-row.active");
  await expect(activeRow.locator(".default-pill")).toHaveCount(1);
  await expect(activeRow.locator("[data-action='set-default-model']")).toHaveCount(0);
  // Swarm auto-routing is inside the page card, not floating in the header.
  const routingCard = view.locator(".models-routing-card");
  await expect(routingCard.locator("[data-setting='swarm_auto_routing']")).toBeVisible();
  await expect(routingCard.locator("[data-role-select='planner']")).toBeVisible();
  await expect(view.locator("header .toggle-row")).toHaveCount(0);
  // Search narrows the grouped list.
  await view.locator("[data-models-search]").fill("mock-model-pro");
  await expect(view.locator(".model-catalog-row")).toHaveCount(1);

  // Turkish locale removes English model/ready/offline leftovers.
  const settingsView = page.locator("[data-shell-view='settings']");
  await page.click("#side-tabs [data-tab='settings']");
  await settingsView.locator("[data-set-locale='tr']").click();
  await page.click("#side-tabs [data-tab='models']");
  await expect(view.locator("[data-models-search]")).toHaveAttribute("placeholder", "Model veya sağlayıcı ara...");
  await expect(view.locator(".models-connect-button")).toContainText("Sağlayıcı Bağla");
  await view.locator("[data-models-search]").fill("");
  await expect(view.locator(".model-catalog-row").filter({ hasText: "mock-model-fast" }).locator(".badge").filter({ hasText: "Hazır" })).toBeVisible();
  await expect(view.locator(".model-catalog-row").filter({ hasText: "mock-model-offline" }).locator(".badge").filter({ hasText: "Çevrimdışı" })).toBeVisible();
  await expect(view).toContainText("Dinamik Swarm Yönlendirme");
  await expect(view).not.toContainText("native coding-agent harness");
  const bodyText = await view.innerText();
  expect(bodyText).not.toContain("Default");
  expect(bodyText).not.toContain("Offline");
  await expectNoOverflow(page, "models tr");
});

test("MCP page simplifies add form into Local/Remote tabs and opens raw config", async ({ page }) => {
  await open(page, "welcome");
  await page.click("#side-tabs [data-tab='mcp']");
  const view = page.locator("[data-shell-view='mcp']");
  await expect(view.locator("[data-mcp-tab='stdio']")).toHaveClass(/active/);
  await expect(view.locator("#mcp-command")).toBeVisible();
  await expect(view.locator("#mcp-url")).toBeHidden();
  await expect(view.locator(".mcp-advanced")).not.toHaveAttribute("open", "");

  await view.locator("[data-mcp-tab='remote']").click();
  await expect(view.locator("#mcp-url")).toBeVisible();
  await expect(view.locator("#mcp-command")).toBeHidden();
  await view.locator("#mcp-auth-mode").selectOption("bearer");
  await expect(view.locator("#mcp-bearer-token")).toBeVisible();
  await expect(view.locator("#mcp-oauth-client-id")).toBeHidden();
  await view.locator("#mcp-auth-mode").selectOption("oauth");
  await expect(view.locator("#mcp-oauth-client-id")).toBeVisible();

  await view.locator(".mcp-advanced summary").click();
  await expect(view.locator("#mcp-headers")).toBeHidden();
  await view.locator("#mcp-auth-mode").selectOption("headers");
  await expect(view.locator("#mcp-oauth-client-id")).toBeHidden();
  await expect(view.locator("#mcp-headers")).toBeVisible();
  await expect(view.locator("#mcp-scope")).toBeVisible();

  await view.locator("[data-action='open-raw-config']").click();
  const modal = page.locator("#modal-card");
  await expect(modal.locator("#raw-config-editor")).toBeVisible();
  await expect(modal.locator("#raw-config-system-open")).toBeVisible();
  await expect(modal).toContainText("/mock/.config/fcode/mcp");
  await modal.locator("#raw-config-editor").fill('{"mcpServers": {"demo": {}}}');
  await modal.locator("#raw-config-save").click();
  await expect(page.locator("#toast")).toContainText("Config saved");
});

test("Plugins and Skills are separate tabs with sources, toggles, scaffold and folder actions", async ({ page }) => {
  await open(page, "welcome");
  await page.click("#side-tabs [data-tab='plugins']");
  const view = page.locator("[data-shell-view='plugins']");
  await expect(view.locator("[data-plugins-tab='plugins']")).toHaveClass(/active/);
  const pluginsSection = view.locator("[data-plugins-section='plugins']");
  await expect(pluginsSection).toContainText("focus-mode");
  await expect(pluginsSection).toContainText("Process");
  await expect(pluginsSection).toContainText("Files");
  await expect(pluginsSection).not.toContainText("/swarm");
  await expect(pluginsSection.locator("[data-action='open-config-folder']").first()).toBeVisible();
  await expect(pluginsSection.locator("[data-action='open-raw-config']")).toBeVisible();

  await view.locator("[data-plugins-tab='skills']").click();
  const skillsSection = view.locator("[data-plugins-section='skills']");
  await expect(skillsSection).toContainText("/swarm");
  await expect(skillsSection).toContainText("Built-in");
  await expect(skillsSection).toContainText("Global");
  await expect(skillsSection).toContainText("Workspace");
  await expect(skillsSection).toContainText("release-checklist");
  const toggle = skillsSection.locator("[data-skill-toggle][data-skill-name='review-notes']");
  await expect(toggle).toHaveAttribute("data-enabled", "1");
  await toggle.click();
  await expect(skillsSection.locator("[data-skill-toggle][data-skill-name='review-notes']")).toHaveAttribute("data-enabled", "0");

  await skillsSection.locator(".skill-create-details summary").click();
  await skillsSection.locator("#skill-create-form input[name='name']").fill("api-audit");
  await skillsSection.locator("#skill-create-form input[name='description']").fill("Audit API contracts");
  await skillsSection.locator("#skill-create-form button[type='submit']").click();
  await expect(skillsSection).toContainText("api-audit");
  await expect(skillsSection).toContainText("Workspace");
  await expectNoOverflow(page, "skills page");
});

test("Memory page supports search, add and delete", async ({ page }) => {
  await open(page, "welcome");
  await page.click("#side-tabs [data-tab='memory']");
  const view = page.locator("[data-shell-view='memory']");
  await expect(view).toContainText("Memory explorer");
  await expect(view).toContainText("Existing semantic invariant");
  await view.locator("#memory-content").fill("New memory entry");
  await view.locator("#memory-remember-form button[type='submit']").click();
  await expect(view).toContainText("New memory entry");
  await view.locator("#memory-search-input").fill("missing");
  await expect(view).toContainText("No memory entries yet.");
  await view.locator("#memory-search-input").fill("");
  await view.locator(".memory-card", { hasText: "New memory entry" }).locator("[data-action='memory-delete']").click();
  await expect(view).not.toContainText("New memory entry");
  await expectNoOverflow(page, "memory page");
});
