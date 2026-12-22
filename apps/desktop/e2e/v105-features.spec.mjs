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

test("session inspector wires advanced session and per-turn options without cluttering the composer", async ({ page }) => {
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=welcome", { waitUntil: "networkidle" });
  await expect(page.locator(".composer-wrap [data-session-options]")).toHaveCount(0);

  await page.click("#inspector-toggle");
  await page.click("#inspector-tabs [data-panel='snapshot']");
  const details = page.locator("[data-session-options]");
  await expect(details).toBeVisible();
  await expect(details).not.toHaveAttribute("open", "");
  await details.locator("summary").click();
  await expect(details).toHaveAttribute("open", "");

  await page.selectOption("#session-runtime-mode", "approval-required");
  await page.fill("#session-system-prompt-append", "Always cite files.");
  await page.fill("#session-max-steps", "12");
  await page.fill("#session-max-tokens", "2048");
  await page.check("#session-trust-mcp");
  await page.fill(
    "#session-mcp-servers",
    JSON.stringify([{ name: "files", command: "fcode-mcp", args: ["--preset", "fcode-filesystem"] }]),
  );
  await page.fill("#turn-max-steps", "5");
  await page.fill("#turn-max-tokens", "1024");
  await page.fill("#turn-model", "mock-provider/mock-model-pro");
  await page.click("#session-options-form button[type='submit']");
  await expect(page.locator("#toast")).toContainText("Session options saved");
  await page.click("#inspector-close");

  await page.fill("#prompt", "Use the configured options.");
  await page.click("#send");
  await expect.poll(() => page.evaluate(() => window.__FCODE_SESSION_POSTS.length)).toBe(1);
  const sessionBody = await page.evaluate(() => window.__FCODE_SESSION_POSTS[0]);
  expect(sessionBody.runtime_mode).toBe("approval-required");
  expect(sessionBody.system_prompt_append).toBe("Always cite files.");
  expect(sessionBody.max_steps).toBe(12);
  expect(sessionBody.max_tokens).toBe(2048);
  expect(sessionBody.trust_mcp).toBe(true);
  expect(sessionBody.mcp_servers).toEqual([
    { name: "files", command: "fcode-mcp", args: ["--preset", "fcode-filesystem"] },
  ]);
  const promptBody = await page.evaluate(() => window.__FCODE_PROMPT_POSTS[0].body);
  expect(promptBody.max_steps).toBe(5);
  expect(promptBody.max_tokens).toBe(1024);
  expect(promptBody.model).toBe("mock-provider/mock-model-pro#high");
  expect(errors).toEqual([]);
});

test("session options reject invalid MCP entries and send explicit untrusted policy", async ({ page }) => {
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=welcome", { waitUntil: "networkidle" });
  await page.click("#inspector-toggle");
  await page.click("#inspector-tabs [data-panel='snapshot']");
  await page.locator("[data-session-options] summary").click();
  await page.selectOption("#session-runtime-mode", "auto");
  await page.fill("#session-mcp-servers", '["not-an-object"]');
  await page.click("#session-options-form button[type='submit']");
  await expect(page.locator("#toast")).toContainText("Each MCP server entry");
  await page.fill("#session-mcp-servers", JSON.stringify([{ name: "files", transport: "stdio", command: "fcode-mcp" }]));
  await page.click("#session-options-form button[type='submit']");
  await expect(page.locator("#toast")).toContainText("Session options saved");
  await page.click("#inspector-close");
  await page.fill("#prompt", "Check explicit trust policy.");
  await page.click("#send");
  await expect.poll(() => page.evaluate(() => window.__FCODE_SESSION_POSTS.length)).toBe(1);
  const sessionBody = await page.evaluate(() => window.__FCODE_SESSION_POSTS[0]);
  expect(sessionBody.runtime_mode).toBe("auto");
  expect(sessionBody.trust_mcp).toBe(false);
  expect(sessionBody.mcp_servers).toEqual([{ name: "files", transport: "stdio", command: "fcode-mcp" }]);
});

test("session inspector renders live session MCP tools from the session endpoint", async ({ page }) => {
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=mcp&session=019b0000-0000-7000-8000-000000000001", { waitUntil: "networkidle" });
  await page.click("#inspector-toggle");
  await page.click("#inspector-tabs [data-panel='snapshot']");
  const live = page.locator("[data-inspector-session-mcp]");
  await expect(live).toBeVisible();
  await expect(live).toContainText("Live session MCP");
  await expect(live).toContainText("2 tools");
  await expect(live).toContainText("fcode-filesystem");
  await expect(live).toContainText("stdio");
  await expect(live).toContainText("trusted");
  await expect(live).toContainText("mcp__fcode-filesystem__read");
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
