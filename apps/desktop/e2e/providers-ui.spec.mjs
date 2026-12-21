// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// E2E provider-interface check: the delete button is visible only for custom
// entries, confirmation calls DELETE, and the list refreshes.

import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

test.use({ viewport: { width: 1440, height: 900 } });

async function open(page, scenario) {
  await page.addInitScript(mockDaemon);
  await page.goto(`/?${scenario}`, { waitUntil: "networkidle" });
}

async function openSettingsHub(page) {
  await page.keyboard.press("Control+,");
  const view = page.locator("[data-shell-view='settings']");
  await expect(view).toBeVisible();
  return view;
}

async function openProvidersTab(page) {
  const settingsView = await openSettingsHub(page);
  await settingsView.locator("[data-settings='providers']").click();
  // The settings hub lives in the shell view, not in a modal.
  const hub = settingsView;
  await expect(hub.locator(".provider-list")).toBeVisible();
  return hub;
}

test("delete button is visible only for custom providers", async ({ page }) => {
  await open(page, "welcome");
  const hub = await openProvidersTab(page);
  const vultrRow = hub.locator(".provider-row", { hasText: "Vultr" });
  await expect(vultrRow).toBeVisible();
  await expect(vultrRow.locator("[data-action='delete-provider']")).toHaveCount(0);
  const customRow = hub.locator(".provider-row", { hasText: "Mock Provider" });
  await expect(customRow.locator("[data-action='delete-provider']")).toHaveCount(1);
});

test("custom provider is removed after confirmation", async ({ page }) => {
  await open(page, "welcome");
  const hub = await openProvidersTab(page);
  const customRow = hub.locator(".provider-row", { hasText: "Mock Provider" });
  await customRow.locator("[data-action='delete-provider']").click();
  const confirm = page.locator("[data-confirm-modal]");
  await expect(confirm).toBeVisible();
  await confirm.click();
  await expect(hub).not.toContainText("Mock Provider");
  await expect(hub).toContainText("Vultr");
});
