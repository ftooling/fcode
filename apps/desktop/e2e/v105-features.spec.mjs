// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// v1.0.5 Desktop coverage: two-step provider setup, advanced mode, honest
// catalog badges, connected MCP tools, and plugin slash commands.

import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

test.use({ viewport: { width: 1440, height: 900 } });

async function open(page, scenario = "chat") {
  await page.addInitScript(mockDaemon);
  await page.goto(`/?scenario=${scenario}`, { waitUntil: "networkidle" });
}

test("two-step provider setup connects with key and opens advanced manual edit", async ({ page }) => {
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  await open(page);
  await page.locator("[data-action='custom-provider']").click();
  const wizard = page.locator("#modal-card .provider-wizard");
  await expect(wizard).toBeVisible();
  await expect(wizard).toHaveAttribute("data-wizard-step", "1");
  await expect(wizard).toContainText("Local servers");
  await expect(wizard.locator("[data-wizard-preset='ollama']")).toBeVisible();
  await expect(wizard.locator("[data-wizard-preset='amazon-bedrock']")).toBeDisabled();
  await expect(wizard.locator("[data-wizard-preset='amazon-bedrock']")).toContainText("Unavailable");
  await expect(wizard.locator("[data-wizard-preset='google-vertex']")).toBeVisible();

  await wizard.locator("[data-wizard-preset='openai']").click();
  await expect(wizard).toHaveAttribute("data-wizard-step", "2");
  await expect(wizard.locator("[data-wizard-connect-key]")).toBeVisible();
  await wizard.locator("[data-wizard-connect-key]").fill("sk-test-v105");
  await wizard.locator("[data-wizard-connect]").click();
  await expect(wizard.locator("[data-wizard-result]")).toContainText("Connection OK");
  const connectBody = await page.evaluate(() => window.__lastConnectBody);
  expect(connectBody.id).toBe("openai");
  expect(connectBody.api_key).toBe("sk-test-v105");
  expect(connectBody.wire).toBe("openai_responses");
  await expect(wizard.locator("[data-wizard-advanced]")).not.toHaveAttribute("open", "");
  await wizard.locator("[data-wizard-advanced] summary").click();
  await expect(wizard.locator("[data-wizard-base-url]")).toBeVisible();
  await expect(wizard.locator("[data-wizard-models]")).toBeVisible();
  await expect(wizard.locator("[data-wizard-new-key-secret]")).toBeVisible();
  expect(errors).toEqual([]);
});

test("vertex provider uses ADC no-key connect and back navigation returns to catalog", async ({ page }) => {
  await open(page);
  await page.locator("[data-action='custom-provider']").click();
  const wizard = page.locator("#modal-card .provider-wizard");
  await wizard.locator("[data-wizard-preset='google-vertex']").click();
  await expect(wizard).toContainText("Application Default Credentials");
  await expect(wizard.locator("[data-wizard-connect-key]")).toHaveCount(0);
  await wizard.locator("[data-wizard-connect]").click();
  await expect(wizard.locator("[data-wizard-result]")).toContainText("Connection OK");
  await wizard.locator("[data-wizard-back]").click();
  await expect(wizard).toHaveAttribute("data-wizard-step", "1");
});

test("MCP page shows connected external tools and plugin slash commands run via daemon", async ({ page }) => {
  await open(page, "mcp");
  await page.click("#side-tabs [data-tab='mcp']");
  const connected = page.locator("[data-mcp-connected]");
  await expect(connected).toBeVisible();
  await expect(connected).toContainText("mcp__fcode-filesystem__read");
  await expect(connected).toContainText("fcode-filesystem");

  await page.click("#side-tabs [data-tab='sessions']");
  await expect(page.locator("#prompt")).toBeVisible();
  const prompt = page.locator("#prompt");
  await prompt.fill("/focus");
  await expect(page.locator("#slash-menu")).toContainText("/focus");
  await prompt.press("Enter");
  await page.click("#send");
  await expect(page.locator("#chat")).toContainText("command ok");
  await expect(page.locator("#chat")).toContainText("focus-mode");
  const commandBody = await page.evaluate(() => window.__lastCommandBody);
  expect(commandBody.command).toBe("/focus");
});

test("onboarding nested provider wizard reads the nested card for connect and test", async ({ page }) => {
  await open(page, "onboarding");
  const onboarding = page.locator(".onboarding-modal");
  await expect(onboarding).toBeVisible();
  await onboarding.locator("[data-onboarding-next]").click();
  await onboarding.locator("[data-onboarding-provider]").click();
  const nested = page.locator("#modal-nested-card .provider-wizard");
  await expect(nested).toBeVisible();
  await expect(nested).toHaveAttribute("data-wizard-step", "1");
  await nested.locator("[data-wizard-preset='openai']").click();
  await expect(nested).toHaveAttribute("data-wizard-step", "2");
  await nested.locator("[data-wizard-connect-key]").fill("sk-nested-v105");
  await nested.locator("[data-wizard-connect]").click();
  await expect(page.locator("#modal-nested-card [data-wizard-result]")).toContainText("Connection OK");
  const connectBody = await page.evaluate(() => window.__lastConnectBody);
  expect(connectBody.id).toBe("openai");
  expect(connectBody.api_key).toBe("sk-nested-v105");
});
