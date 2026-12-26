// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Focused Playwright coverage for the v1.0.2 desktop UX guarantees. Every
// test runs against the deterministic browser daemon mock and stays inside a
// single page context, so no real network, daemon, or credentials are needed.

import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

const SESSION_ID = "019b0000-0000-7000-8000-000000000001";
const IMPORT_SECRET_1 = "${IMPORT_SECRET_1}";
const BUNDLED_MCPS = [
  "fcode-filesystem",
  "fcode-git",
  "fcode-memory",
  "fcode-web",
  "fcode-diagnostics",
  "fcode-docs",
];

test.use({ viewport: { width: 1440, height: 900 } });

async function open(page, scenario, options = {}) {
  await page.addInitScript(mockDaemon);
  const query = new URLSearchParams({ scenario });
  if (options.session) query.set("session", options.session);
  await page.goto(`/?${query.toString()}`, { waitUntil: "networkidle" });
}

async function openSettingsHub(page) {
  await page.keyboard.press("Control+,");
  const view = page.locator("[data-shell-view='settings']");
  await expect(view).toBeVisible();
  return view;
}

async function assertFloatingBounds(page, selector, label) {
  const el = page.locator(selector);
  await expect(el, `${label} must be visible`).toBeVisible();
  const rect = await el.evaluate((node) => {
    const r = node.getBoundingClientRect();
    return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, innerWidth: window.innerWidth, innerHeight: window.innerHeight };
  });
  expect(rect.left, `${label} left >= 8`).toBeGreaterThanOrEqual(8);
  expect(rect.top, `${label} top >= 8`).toBeGreaterThanOrEqual(8);
  expect(rect.right, `${label} right <= innerWidth - 8`).toBeLessThanOrEqual(rect.innerWidth - 8 + 1);
  expect(rect.bottom, `${label} bottom <= innerHeight - 8`).toBeLessThanOrEqual(rect.innerHeight - 8 + 1);
}

async function horizontalOverflow(page) {
  return page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
}

test("permission pill opens a selectable four-mode dropdown", async ({ page }) => {
  await open(page, "welcome");
  const pill = page.locator("#permission-pill");
  const menu = page.locator("#mode-menu");

  await expect(pill).toHaveText("Auto Edit");
  await expect(pill).toHaveAttribute("data-mode", "auto-edit");
  await page.click("#permission-pill");
  await expect(menu).toBeVisible();
  for (const mode of ["ask", "plan", "auto-edit", "swarm-auto"]) {
    await expect(menu.locator(`[data-mode-option='${mode}']`)).toBeVisible();
  }
  const descriptions = await menu.locator(".mode-option small").allTextContents();
  expect(descriptions.filter((text) => text.trim().length > 0)).toHaveLength(4);
  // Opening the dropdown must never cycle the mode as the old pill did.
  await expect(pill).toHaveText("Auto Edit");
  await expect(pill).toHaveAttribute("data-mode", "auto-edit");

  await page.click("#mode-menu [data-mode-option='ask']");
  await expect(menu).toBeHidden();
  await expect(pill).toHaveText("Ask");
  await expect(pill).toHaveAttribute("data-mode", "ask");

  await page.click("#permission-pill");
  await expect(menu.locator("[data-mode-option='ask']")).toHaveAttribute("aria-checked", "true");
  await expect(menu.locator("[data-mode-option='ask'] .mode-option-mark")).toHaveText("✓");
});

test("GFM tables, fenced code, and twelve read calls render cleanly", async ({ page }) => {
  await open(page, "markdown", { session: SESSION_ID });
  const chat = page.locator("#chat");

  await expect(chat.locator("table.md-table")).toBeVisible();
  await expect(chat.locator("table.md-table")).toContainText("Tool");
  await expect(chat.locator("table.md-table")).toContainText("Status");
  await expect(chat).not.toContainText("| Tool |");

  await expect(chat.locator(".code-block").first().locator(".code-copy")).toBeVisible();
  await expect(chat.locator(".code-preview-btn").first()).toBeVisible();

  const group = chat.locator(".tool-group");
  await expect(group).toHaveCount(1);
  await expect(group.locator(".tool-group-summary")).toContainText("Explored");
  await expect(group.locator(".tool-group-count")).toHaveText("12");
  await expect(group).not.toHaveAttribute("open", "");
  await expect(group.locator(".tool-card").first()).toBeHidden();

  await group.locator("> summary").click();
  await expect(group).toHaveAttribute("open", "");
  await expect(group.locator(".tool-card")).toHaveCount(12);
  await expect(group.locator(".tool-card").first()).toBeVisible();
});

test("approval banner auto-dismisses after an approve-for-session decision", async ({ page }) => {
  await open(page, "approval", { session: SESSION_ID });
  await expect(page.locator(".approval-card")).toHaveCount(1);

  await page.click("[data-approval='approve_for_session']");
  await expect(page.locator(".approval-card")).toHaveCount(0);
  await expect(page.locator("#chat")).toContainText("approval approved for session");
});

test("persistent sidebar stays visible across Automations, MCP, Plugins, Models, Memory, and Settings", async ({ page }) => {
  await open(page, "welcome");
  const panel = page.locator("#side-panel");
  await expect(panel).toBeHidden();

  for (const [tab, viewName] of [
    ["schedules", "automations"],
    ["mcp", "mcp"],
    ["plugins", "plugins"],
    ["models", "models"],
    ["memory", "memory"],
    ["settings", "settings"],
  ]) {
    await page.click(`#side-tabs [data-tab='${tab}']`);
    await expect(page.locator(`[data-shell-view='${viewName}']`)).toBeVisible();
    const sidebarState = await page.evaluate(() => {
      const sb = document.querySelector("#sidebar");
      const r = sb.getBoundingClientRect();
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return { width: r.width, covered: !(hit && (hit === sb || sb.contains(hit))) };
    });
    expect(sidebarState.width, `${viewName}: sidebar width >= 180`).toBeGreaterThanOrEqual(180);
    expect(sidebarState.covered, `${viewName}: sidebar center must remain uncovered`).toBe(false);
  }

  const mcpView = page.locator("[data-shell-view='mcp']");
  await page.click("#side-tabs [data-tab='mcp']");
  await expect(mcpView).toContainText("Native presets");
  await expect(mcpView.locator("[data-action='open-raw-config']")).toBeVisible();
  for (const preset of BUNDLED_MCPS) {
    await expect(mcpView.locator(`[data-mcp-preset='${preset}']`)).toBeVisible();
  }

  await page.click("#side-tabs [data-tab='plugins']");
  const pluginsView = page.locator("[data-shell-view='plugins']");
  await expect(pluginsView.locator("[data-plugins-tab='plugins']")).toBeVisible();
  await expect(pluginsView.locator("[data-plugins-tab='skills']")).toBeVisible();
  await expect(pluginsView).toContainText("focus-mode");
  await expect(pluginsView.locator("[data-action='open-raw-config']")).toBeVisible();
  await pluginsView.locator("[data-plugins-tab='skills']").click();
  await expect(pluginsView).toContainText("/swarm");
  await expect(pluginsView).toContainText("release-checklist");

  await page.click("#side-tabs [data-tab='models']");
  const modelsView = page.locator("[data-shell-view='models']");
  await expect(modelsView.locator("[data-models-search]")).toBeVisible();
  await expect(modelsView.locator("[data-action='set-default-model']").first()).toBeVisible();
});

test("multi-repo parent detection lists all three child repositories", async ({ page }) => {
  await open(page, "multirepo", { session: SESSION_ID });
  await expect(page.locator("#branch")).toContainText("3 git repos");
  await expect(page.locator("#branch")).not.toContainText("not a git repo");
  await expect(page.locator("#deck-branch-name")).toContainText("3 git repos");

  await page.click("#deck-branch");
  const menu = page.locator("#repo-menu");
  await assertFloatingBounds(page, "#repo-menu", "repo-menu");
  await expect(menu.locator("[data-picker-item^='repo:']")).toHaveCount(3);
  for (const name of ["EarthquakeSim", "Memoryze", "blog"]) {
    await expect(menu).toContainText(name);
  }
  // The multi-repo picker also exposes branches and branch creation for the active repo.
  await expect(menu.locator("[data-picker-item^='branch:']").first()).toBeVisible();
  await expect(menu).toContainText("Create new branch");
});

test("environment picker exposes WSL and SSH targets inside SearchablePicker", async ({ page }) => {
  await open(page, "welcome");
  await page.click("#environment-pill");
  const menu = page.locator("#env-menu");

  await assertFloatingBounds(page, "#env-menu", "env-menu");
  await expect(menu.locator("[data-picker-item='local']")).toBeVisible();
  await expect(menu.locator("[data-picker-item='wsl:Ubuntu-24.04']")).toContainText("Ubuntu-24.04");
  await expect(menu.locator("[data-picker-item='ssh:prod-eu']")).toContainText("prod-eu");
  await expect(menu).toContainText("deploy@198.51.100.10");
});

test("Turkish Q AltGr + comma never opens Settings while plain Control+, does", async ({ page }) => {
  await open(page, "welcome");
  await expect(page.locator("[data-shell-view='settings']")).toBeHidden();

  await page.locator("#prompt").focus();
  await page.locator("#prompt").evaluate((element) => {
    const event = new KeyboardEvent("keydown", {
      key: ",",
      code: "Comma",
      ctrlKey: true,
      altKey: true,
      bubbles: true,
      cancelable: true,
    });
    Object.defineProperty(event, "getModifierState", {
      configurable: true,
      value: (key) => key === "AltGraph",
    });
    element.dispatchEvent(event);
  });
  await expect(page.locator("[data-shell-view='settings']")).toBeHidden();

  await page.keyboard.press("Control+,");
  const settingsView = page.locator("[data-shell-view='settings']");
  await expect(settingsView).toBeVisible();
  await expect(settingsView).toContainText("Settings");
});

test("nine themes and EN/TR switching keep the shell overflow-free", async ({ page }) => {
  await open(page, "welcome");
  const settingsView = await openSettingsHub(page);
  await settingsView.locator("[data-settings='appearance']").click();

  const themeSelect = settingsView.locator("[data-setting='theme']");
  await expect(themeSelect.locator("option")).toHaveCount(9);

  for (const theme of ["tokyo-night", "light"]) {
    await themeSelect.selectOption(theme);
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    expect(await horizontalOverflow(page), `${theme} horizontal overflow`).toBeLessThanOrEqual(0);
  }

  await settingsView.locator("[data-settings='general']").click();
  await settingsView.locator("[data-set-locale='tr']").click();
  await expect(page.locator("html")).toHaveAttribute("lang", "tr");
  expect(await horizontalOverflow(page), "tr horizontal overflow").toBeLessThanOrEqual(0);
});

test("onboarding wizard opens Connect a provider on top and keeps simple privacy toggle", async ({ page }) => {
  await open(page, "onboarding");
  const wizard = page.locator(".onboarding-modal");

  await expect(wizard).toBeVisible();
  await expect(wizard).toContainText("Welcome to fcode");
  await expect(wizard.locator(".onboarding-step")).toHaveCount(4);

  await wizard.locator("[data-onboarding-theme='tokyo-night']").click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "tokyo-night");
  await wizard.locator("[data-onboarding-locale='tr']").click();
  await expect(page.locator("html")).toHaveAttribute("lang", "tr");

  await wizard.locator("[data-onboarding-next]").click();
  await expect(wizard).toContainText("Yapay zekânı bağla");
  await wizard.locator("[data-onboarding-provider]").click();
  await expect(page.locator("#modal-nested")).toBeVisible();
  await expect(page.locator("#modal-nested-card .provider-wizard")).toBeVisible();
  const stacked = await page.evaluate(() => {
    const onboardingZ = Number(getComputedStyle(document.querySelector(".onboarding-modal")).zIndex || 0);
    const nestedZ = Number(getComputedStyle(document.querySelector("#modal-nested")).zIndex || 0);
    return { onboardingZ, nestedZ };
  });
  expect(stacked.nestedZ).toBeGreaterThan(stacked.onboardingZ);
  await page.locator("#modal-nested-card [data-provider-catalog-search]").fill("openai");
  await page.locator("#modal-nested-card [data-close-modal]").first().click();
  await expect(page.locator("#modal-nested")).toBeHidden();
  await expect(wizard).toContainText("Yapay zekânı bağla");

  await wizard.locator("[data-onboarding-next]").click();
  await expect(wizard).toContainText("Gizlilik ve tanılama");
  await expect(wizard).not.toContainText("PostHog Cloud EU");
  await expect(wizard).not.toContainText("localhost:4318");
  await wizard.locator("[data-onboarding-next]").click();
  await expect(wizard).toContainText("Yerleşik araçlar");
  await expect(wizard.locator(".onboarding-mcp.active")).toHaveCount(6);
  await expect(wizard).toContainText("fcode-docs");

  await wizard.locator("[data-onboarding-finish]").click();
  await expect(page.locator(".onboarding-modal")).toHaveCount(0);
});

test("config importer masks secrets and applies only with explicit confirmation", async ({ page }) => {
  await open(page, "welcome");
  const settingsView = await openSettingsHub(page);
  await settingsView.locator("[data-settings='providers']").click();
  await settingsView.locator("[data-action='open-importer-modal']").click();

  const importer = page.locator(".importer-modal");
  await expect(importer).toBeVisible();
  await expect(importer).toContainText("Claude Code");
  await expect(importer).toContainText("OpenCode");

  await importer.locator("[data-import-preview]").click();
  const diff = importer.locator("[data-import-diff]");
  await expect(diff).toContainText(IMPORT_SECRET_1);
  await expect(diff.locator(".secret-mask")).toHaveCount(1);

  await importer.locator("[data-import-apply]").click();
  await expect(page.locator(".importer-modal")).toHaveCount(0);
  const bodies = await page.evaluate(() => window.__FCODE_IMPORT_APPLY_BODIES ?? []);
  expect(bodies.some((body) => body.confirm === true)).toBe(true);

  const rejectedWithoutConfirm = await page.evaluate(async () => {
    try {
      await window.__TAURI_INTERNALS__.invoke("daemon_post", {
        path: "/api/v1/import/apply",
        body: JSON.stringify({ sources: ["claude"] }),
      });
      return false;
    } catch {
      return true;
    }
  });
  expect(rejectedWithoutConfirm).toBe(true);
});

test("artifact preview stays sandboxed without same-origin access", async ({ page }) => {
  await open(page, "markdown", { session: SESSION_ID });
  await expect(page.locator("#artifacts-pill")).toBeVisible();

  await page.locator("#chat .code-preview-btn").first().click();
  const drawer = page.locator("#artifacts-drawer");
  await expect(drawer).toBeVisible();

  const frame = drawer.locator("iframe.artifact-frame");
  await expect(frame).toHaveAttribute("sandbox", "allow-scripts");
  const sandbox = await frame.getAttribute("sandbox");
  expect(sandbox).not.toContain("allow-same-origin");

  const srcdoc = await frame.getAttribute("srcdoc");
  expect(srcdoc).toContain("Content-Security-Policy");
  expect(srcdoc).toContain("default-src 'none'");
});

test("diagnostics opt-in is explicit and bug reports are scrubbed", async ({ page }) => {
  await open(page, "welcome");
  const settingsView = await openSettingsHub(page);
  await settingsView.locator("[data-settings='telemetry']").click();

  const toggle = settingsView.locator("[data-setting='diagnostics_enabled']");
  await expect(toggle).not.toBeChecked();
  await toggle.check();
  await expect(toggle).toBeChecked();

  await settingsView.locator("[data-action='telemetry-bug-report']").click();
  const preview = page.locator("#modal-card pre.bug-report-preview");
  await expect(preview).toBeVisible();
  await expect(preview).toContainText("/home/<USER>/");
  await expect(page.locator("#modal-card a.primary-button")).toHaveAttribute(
    "href",
    /github\.com\/ftooling\/fcode\/issues\/new/,
  );
});

test("updater surfaces v1.5.0 and applies a SHA256-verified download", async ({ page }) => {
  await open(page, "update");
  const settingsView = await openSettingsHub(page);
  await settingsView.locator("[data-settings='updates']").click();

  const card = settingsView.locator("[data-updater-card]");
  await expect(card).toBeVisible();
  await expect(card).toContainText("Update available");
  await expect(card).toContainText("v1.5.0");

  const apply = card.locator("[data-update-apply]");
  await expect(apply).toBeEnabled();
  await apply.click();
  await expect(page.locator("#toast")).toContainText("sha256 verified");

  const applies = await page.evaluate(() => Number(window.__FCODE_UPDATE_APPLIES ?? 0));
  expect(applies).toBeGreaterThanOrEqual(1);
});

test("popovers stay inside 8px viewport bounds including ask and This Computer", async ({ page }) => {
  await open(page, "welcome");
  await page.click("#permission-pill");
  await assertFloatingBounds(page, "#mode-menu", "ask mode-menu");
  await page.keyboard.press("Escape");

  await page.click("#environment-pill");
  await assertFloatingBounds(page, "#env-menu", "This Computer env-menu");
  await page.keyboard.press("Escape");

  await page.click("#model-button");
  await assertFloatingBounds(page, "#model-menu", "model-menu");
  await page.keyboard.press("Escape");

  await page.click("#workspace-menu-button");
  await assertFloatingBounds(page, "#workspace-menu", "workspace-menu");
});

test("inline form Enter submit never reloads page and Turkish plugin toggle never inverts", async ({ page }) => {
  await open(page, "welcome");
  await page.evaluate(() => { window.__fcodeNoReloadSentinel = 42; });

  await page.click("#side-tabs [data-tab='plugins']");
  const nameInput = page.locator("#plugin-create-form input[name='name']");
  await nameInput.fill("no-reload-plugin");
  await nameInput.press("Enter");
  await expect(page.locator("[data-shell-view='plugins']")).toContainText("no-reload-plugin");
  expect(await page.evaluate(() => window.__fcodeNoReloadSentinel)).toBe(42);

  await page.click("#side-tabs [data-tab='sessions']");
  await page.click("#inspector-toggle");
  await page.click("#inspector-tabs [data-panel='memory']");
  const memSearch = page.locator("#memory-search-form #memory-search");
  await memSearch.fill("invariant");
  await memSearch.press("Enter");
  await expect(page.locator("#inspector-body")).toContainText("Existing semantic invariant");
  expect(await page.evaluate(() => window.__fcodeNoReloadSentinel)).toBe(42);

  await page.click("#inspector-close");

  // Switch to Turkish locale and verify plugin toggle flips accurately enable <-> disable.
  const settingsView = await openSettingsHub(page);
  await settingsView.locator("[data-settings='general']").click();
  await settingsView.locator("[data-set-locale='tr']").click();
  await expect(page.locator("html")).toHaveAttribute("lang", "tr");

  await settingsView.locator("[data-settings='skills']").click();
  const swarmToggle = settingsView.locator("[data-skill-toggle][data-skill-name='swarm']");
  await expect(swarmToggle).toHaveAttribute("data-enabled", "1");
  await swarmToggle.click();
  await expect(swarmToggle).toHaveAttribute("data-enabled", "0");
  await swarmToggle.click();
  await expect(swarmToggle).toHaveAttribute("data-enabled", "1");
});

test("onboarding modal closes on Escape and inspector does not trap Tab focus", async ({ page }) => {
  await open(page, "onboarding");
  const wizard = page.locator(".onboarding-modal");
  await expect(wizard).toBeVisible();

  await page.keyboard.press("Escape");
  await expect(wizard).toHaveCount(0);

  await page.click("#inspector-toggle");
  await expect(page.locator("#app")).toHaveClass(/inspector-open/);
  await page.locator("#inspector-close").focus();
  let insideInspector = true;
  for (let i = 0; i < 12; i += 1) {
    await page.keyboard.press("Tab");
    insideInspector = await page.evaluate(() => {
      const ins = document.querySelector("#inspector");
      return Boolean(ins && ins.contains(document.activeElement));
    });
    if (!insideInspector) break;
  }
  expect(insideInspector).toBe(false);
});

test("compact queue strip stays single-line and supports Send now, Edit, and Cancel", async ({ page }) => {
  await open(page, "slow", { session: SESSION_ID });
  const prompt = page.locator("#prompt");
  await prompt.fill("First turn to keep the session busy while queuing follow-ups");
  await prompt.press("Enter");

  const longFollowUp = "Second very long follow-up message that previously wrapped into a massive wall blocking eighty percent of the conversation transcript";
  await prompt.fill(longFollowUp);
  await prompt.press("Enter");

  const queueBar = page.locator("#queue-slot .queue-bar");
  await expect(queueBar).toBeVisible();
  const box = await queueBar.boundingBox();
  expect(box?.height ?? 999, "compact queue strip height <= 48px").toBeLessThanOrEqual(48);

  await expect(queueBar.locator("[data-action='queue-send-now']")).toBeVisible();
  await expect(queueBar.locator("[data-action='queue-edit']")).toBeVisible();
  await expect(queueBar.locator("[data-action='queue-remove']")).toBeVisible();

  await queueBar.locator("[data-action='queue-edit']").click();
  await expect(prompt).toHaveValue(longFollowUp);
  await expect(queueBar).toHaveCount(0);

  await prompt.press("Enter");
  await expect(queueBar).toBeVisible();
  await queueBar.locator("[data-action='queue-send-now']").click();
  await expect(queueBar.locator(".queue-mode")).toHaveClass(/mode-steer/);
  await queueBar.locator("[data-action='queue-remove']").click();
  await expect(queueBar).toHaveCount(0);
});

test("multi-category tool calls group cleanly and Session Info copies metadata", async ({ page }) => {
  await open(page, "dogfooding", { session: SESSION_ID });
  const chat = page.locator("#chat");

  const groups = chat.locator(".tool-group");
  await expect(groups).toHaveCount(2);
  await expect(groups.nth(0)).toContainText("Fetched");
  await expect(groups.nth(0).locator(".tool-group-count")).toHaveText("5");
  await expect(groups.nth(0).locator(".tool-group-error")).toContainText("1");
  await expect(groups.nth(1)).toContainText("Ran");
  await expect(groups.nth(1).locator(".tool-group-count")).toHaveText("3");

  await page.click("#session-info-btn");
  await assertFloatingBounds(page, "#session-info", "session-info");
  const infoCard = page.locator("#session-info");
  await expect(infoCard).toContainText(SESSION_ID.slice(0, 8));
  await expect(infoCard.locator("[data-copy-session-id]")).toBeVisible();
  await expect(infoCard.locator("[data-copy-resume]")).toBeVisible();
  await expect(infoCard.locator("[data-copy-details]")).toBeVisible();
  await expect(infoCard.locator("[data-copy-transcript]")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(infoCard).toBeHidden();
});

test("welcome copy, clean workspace title, and single plus Open Folder keep UI tidy", async ({ page }) => {
  await open(page, "welcome");
  const title = await page.title();
  expect(title).toBe("fcode");

  const openFolderButtons = await page.locator("#project-tree [data-action='pick-folder']").allTextContents();
  for (const label of openFolderButtons) {
    expect(label).not.toContain("+ +");
  }
  await expect(page.locator("#sidebar")).not.toContainText("\\\\?\\UNC\\");
  await expect(page.locator(".welcome")).not.toContainText("swarm speak");
});

test("tool group stays open across streaming updates and same-model sync stays silent", async ({ page }) => {
  await open(page, "dogfooding", { session: SESSION_ID });
  const group = page.locator("#chat .tool-group").first();
  await expect(group).toBeVisible();
  await group.locator("> summary").click();
  await expect(group).toHaveAttribute("open", "");
  await page.waitForTimeout(1200);
  await expect(group).toHaveAttribute("open", "");

  await page.evaluate((sessionId) => {
    window.__fcodeMock.pushEvent(sessionId, {
      type: "assistant_message",
      data: { text: "Streaming update arrives while the group is open.", model: "mock-provider/mock-model-fast" },
    });
  }, SESSION_ID);
  await expect(page.locator("#chat")).toContainText("Streaming update arrives while the group is open.", { timeout: 6000 });
  await expect(group).toHaveAttribute("open", "");

  // The dogfooding journal includes a same-model model_changed event; it must
  // never produce a fake `model switched · X → X` system note.
  await expect(page.locator("#chat")).not.toContainText("model switched");
});

test("scroll anchoring follows at bottom and never jumps while reading above", async ({ page }) => {
  await open(page, "longchat", { session: SESSION_ID });
  const chat = page.locator("#chat");
  await expect(chat.locator(".message")).toHaveCount(36);
  await expect.poll(() => chat.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight), { timeout: 6000 }).toBeLessThan(45);

  await page.evaluate((sessionId) => {
    window.__fcodeMock.pushEvent(sessionId, {
      type: "assistant_message",
      data: { text: "Pinned follow update", model: "mock-provider/mock-model-fast" },
    });
  }, SESSION_ID);
  await expect(chat).toContainText("Pinned follow update", { timeout: 6000 });
  await expect.poll(() => chat.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight)).toBeLessThan(45);

  await chat.evaluate((el) => {
    el.scrollTop = 140;
  });
  await page.waitForTimeout(150);
  const beforeTop = await chat.evaluate((el) => el.scrollTop);
  await page.evaluate((sessionId) => {
    window.__fcodeMock.pushEvent(sessionId, {
      type: "assistant_message",
      data: { text: "Detached follow update", model: "mock-provider/mock-model-fast" },
    });
  }, SESSION_ID);
  await expect(chat).toContainText("Detached follow update", { timeout: 6000 });
  const after = await chat.evaluate((el) => ({
    top: el.scrollTop,
    distance: el.scrollHeight - el.scrollTop - el.clientHeight,
  }));
  expect(Math.abs(after.top - beforeTop), "reading position must not jump while scrolled up").toBeLessThan(30);
  expect(after.distance).toBeGreaterThan(40);
});

test("project environment syncs badges, left-bottom picker, remote browser, and project labels", async ({ page }) => {
  await open(page, "welcome");
  const sidebarEnv = page.locator("#environment-pill-sidebar");
  await expect(sidebarEnv).toBeVisible();
  await sidebarEnv.click();
  const menu = page.locator("#env-menu");
  await expect(menu).toBeVisible();
  await menu.locator("[data-picker-item='wsl:Ubuntu-24.04']").click();

  const modal = page.locator("#modal");
  await expect(modal).toBeVisible();
  const browser = modal.locator("#remote-browser");
  await expect(browser).toBeVisible();
  await expect(modal).toContainText("WSL");
  await expect(sidebarEnv).toContainText("WSL · Ubuntu-24.04");
  await expect(page.locator("#environment-deck")).toContainText("WSL · Ubuntu-24.04");

  await browser.locator("[data-rb-entry]").first().click();
  await expect(browser.locator(".remote-browser-path")).toContainText("/home/user/fcode");
  await browser.locator("[data-rb-select]").click();
  await expect(modal).toBeHidden();
  await expect(page.locator("#environment-deck")).toContainText("WSL · Ubuntu-24.04");
  await expect(page.locator("#workspace-path")).toContainText("wsl://Ubuntu-24.04/home/user/fcode");
  await expect(page.locator("#project-tree .env-badge", { hasText: "WSL" }).first()).toBeVisible();
  await expect(page.locator("#project-tree .env-badge", { hasText: "Local" }).first()).toBeVisible();

  await sidebarEnv.click();
  await expect(menu).toBeVisible();
  await menu.locator("[data-picker-item='local']").click();
  await expect(page.locator("#environment")).toContainText("This Computer");
  await expect(page.locator("#environment-deck")).toContainText("This Computer");
});

test("pasted image shows composer thumbnail, lightbox, and chat bubble preview", async ({ page }) => {
  const pngDataUrl =
    "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8/5+hHgAHggJ/PchI7wAAAABJRU5ErkJggg==";
  await open(page, "chat", { session: SESSION_ID });
  const prompt = page.locator("#prompt");
  await prompt.evaluate((element, dataUrl) => {
    const bytes = Uint8Array.from(atob(dataUrl.split(",")[1]), (char) => char.charCodeAt(0));
    const file = new File([bytes], "screenshot.png", { type: "image/png" });
    const transfer = new DataTransfer();
    transfer.items.add(file);
    const event = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(event, "clipboardData", { value: transfer });
    element.dispatchEvent(event);
  }, pngDataUrl);

  const thumb = page.locator("#attachments .attachment-thumb");
  await expect(thumb).toBeVisible({ timeout: 5000 });
  await thumb.click();
  await expect(page.locator("#image-lightbox")).toBeVisible();
  await expect(page.locator("#image-lightbox .image-lightbox-image")).toHaveAttribute("src", /^data:image\/png;base64,/);
  await page.keyboard.press("Escape");
  await expect(page.locator("#image-lightbox")).toBeHidden();

  await prompt.fill("Describe this screenshot");
  await prompt.press("Enter");
  const messageThumb = page.locator(".message.user .message-image-thumb");
  await expect(messageThumb).toBeVisible({ timeout: 8000 });
  await messageThumb.click();
  await expect(page.locator("#image-lightbox")).toBeVisible();
  await expect(page.locator("#image-lightbox .image-lightbox-image")).toHaveAttribute("src", /^data:image\/png;base64,/);
  await page.locator("#image-lightbox [data-image-lightbox-close]").last().click();
  await expect(page.locator("#image-lightbox")).toBeHidden();
});
