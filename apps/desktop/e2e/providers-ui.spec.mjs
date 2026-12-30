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

// The mock daemon's manage payload matches the real `provider_entry` shape:
// ids and wires only, no names. Custom providers outside the catalog therefore
// render with their raw id, exactly like against the real daemon.
test("delete button is visible only for custom providers", async ({ page }) => {
  await open(page, "welcome");
  const hub = await openProvidersTab(page);
  const vultrRow = hub.locator(".provider-row", { hasText: "Vultr" });
  await expect(vultrRow).toBeVisible();
  await expect(vultrRow.locator("[data-action='delete-provider']")).toHaveCount(0);
  const customRow = hub.locator(".provider-row", { hasText: "mock-provider" });
  await expect(customRow.locator("[data-action='delete-provider']")).toHaveCount(1);
});

test("custom provider is removed after confirmation", async ({ page }) => {
  await open(page, "welcome");
  const hub = await openProvidersTab(page);
  const customRow = hub.locator(".provider-row", { hasText: "mock-provider" });
  await customRow.locator("[data-action='delete-provider']").click();
  const confirm = page.locator("[data-confirm-modal]");
  await expect(confirm).toBeVisible();
  await confirm.click();
  await expect(hub).not.toContainText("mock-provider");
  await expect(hub).toContainText("Vultr");
});

test("ready providers sort first, offline last, with catalog names and auth hints", async ({ page }) => {
  await open(page, "welcome");
  const hub = await openProvidersTab(page);
  const states = await hub
    .locator(".provider-list .provider-row .provider-row-state")
    .evaluateAll((els) => els.map((el) => (el.classList.contains("ready") ? "ready" : "offline")));
  expect(states.length).toBeGreaterThanOrEqual(4);
  const firstOffline = states.indexOf("offline");
  const lastReady = states.lastIndexOf("ready");
  expect(firstOffline, `offline providers must sort last: ${states.join(", ")}`).toBeGreaterThan(lastReady);
  // Names and auth hints are not in the managed payload; they resolve from
  // the daemon catalog and the wizard preset table by provider id.
  const vertexRow = hub.locator(".provider-row", { hasText: "Google Vertex AI" });
  await expect(vertexRow).toHaveCount(1);
  await expect(vertexRow.locator(".provider-row-hint")).toHaveText("Sign-in");
  const ollamaRow = hub.locator(".provider-row", { hasText: "Ollama" });
  await expect(ollamaRow.locator(".provider-row-hint")).toHaveText("Local");
  const lmstudioRow = hub.locator(".provider-row", { hasText: "LM Studio" });
  await expect(lmstudioRow.locator(".provider-row-hint")).toHaveText("Local");
  const vultrRow = hub.locator(".provider-row", { hasText: "Vultr" });
  await expect(vultrRow.locator(".provider-row-hint")).toHaveText("API key");
  // The offline badge must sit on the unconfigured providers, ready on the live ones.
  await expect(ollamaRow.locator(".provider-row-state")).toHaveClass(/offline/);
  await expect(vultrRow.locator(".provider-row-state")).toHaveClass(/ready/);
});
