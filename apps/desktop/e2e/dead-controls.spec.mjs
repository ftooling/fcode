// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Permanent dead-control guard. Traverses every shell view and every Settings
// tab, opens the major dialogs, and fails if any visible button, link, or
// role=button control has no live handler, href, or action marker.

import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

test.use({ viewport: { width: 1440, height: 900 } });

const WIRED_ACTIONS = new Set([
  "about-check-updates",
  "about-copy-system-info",
  "about-release-notes",
  "about-report-bug",
  "automation-apply",
  "automation-refine-chat",
  "bug-report-copy",
  "clone-repo",
  "close-automations-studio",
  "custom-provider",
  "delete-provider",
  "manual-path",
  "mcp-remove",
  "mcp-toggle",
  "memory-delete",
  "new-worktree",
  "open-automations",
  "open-automations-studio",
  "open-config-folder",
  "open-importer-modal",
  "open-provider-wizard",
  "open-raw-config",
  "open-settings-hub",
  "open-swarm-inspector",
  "open-updater-modal",
  "pick-folder",
  "plan-automation",
  "queue-edit",
  "queue-remove",
  "queue-send-now",
  "refresh-memory",
  "remove-attachment",
  "schedule-edit-planner",
  "schedule-remove",
  "schedule-run",
  "schedule-toggle",
  "search",
  "session",
  "set-default-model",
  "start-swarm",
  "telemetry-bug-report",
  "telemetry-export",
  "telemetry-push",
  "toggle-mascot-animation",
  "toggle-mcp-add",
  "new-window",
  "report-error",
  "dismiss-report-error",
  "use-automation-suggestion",
]);

const WIRED_DATA_ATTRS = new Set([
  "data-settings",
  "data-tab",
  "data-panel",
  "data-terminal",
  "data-close-modal",
  "data-confirm-modal",
  "data-approval",
  "data-approval-inspect",
  "data-diff-mode",
  "data-diff-copy",
  "data-diff-revert",
  "data-tree-project",
  "data-tree-session",
  "data-project-new-session",
  "data-project-menu",
  "data-session-rename",
  "data-session-menu",
  "data-set-locale",
  "data-skill-toggle",
  "data-plugins-tab",
  "data-plugin-toggle",
  "data-plugin-reload",
  "data-plugin-execute",
  "data-plugin-delete",
  "data-mcp-tab",
  "data-mcp-preset",
  "data-mcp-toggle",
  "data-mcp-remove",
  "data-wizard-preset",
  "data-wizard-back",
  "data-wizard-custom",
  "data-wizard-connect",
  "data-wizard-connect-key",
  "data-wizard-advanced-toggle",
  "data-wizard-discover",
  "data-wizard-save",
  "data-wizard-add-key",
  "data-wizard-test-key",
  "data-wizard-delete-key",
  "data-wizard-toggle-key",
  "data-wizard-close",
  "data-update-check",
  "data-update-apply",
  "data-update-notes",
  "data-update-channel",
  "data-update-auto-download",
  "data-update-restart",
  "data-whats-new-close",
  "data-report-copy",
  "data-updater-close",
  "data-release-notes-close",
  "data-import-preview",
  "data-import-apply",
  "data-import-close",
  "data-onboarding-provider",
  "data-onboarding-import",
  "data-onboarding-skip",
  "data-onboarding-back",
  "data-onboarding-next",
  "data-onboarding-finish",
  "data-onboarding-locale",
  "data-onboarding-theme",
  "data-onboarding-diagnostics",
  "data-onboarding-posthog",
  "data-artifact-copy",
  "data-artifact-save",
  "data-artifact-close",
  "data-artifact-mode",
  "data-mode-option",
  "data-reasoning-option",
  "data-model",
  "data-orchestrator-mode",
  "data-rb-entry",
  "data-rb-crumb",
  "data-rb-recent",
  "data-rb-up",
  "data-rb-home",
  "data-rb-select",
  "data-queue-send-now",
  "data-queue-edit",
  "data-queue-remove",
  "data-attachment-remove",
  "data-copy-code",
  "data-copy-message",
  "data-copy-details",
  "data-copy-resume",
  "data-copy-session-id",
  "data-copy-transcript",
  "data-open-artifact-lang",
  "data-edit-resend",
  "data-example",
  "data-workspace",
  "data-pin",
  "data-image-lightbox-close",
  "data-wordmark",
  "data-session-info-close",
  "data-context-item",
  "data-command-index",
  "data-note-delete",
  "data-note-export",
  "data-vertical-command",
  "data-vertical-refresh",
  "data-vertical-action",
]);

const WIRED_IDS = new Set([
  "send",
  "stop-button",
  "attach-button",
  "terminal-button",
  "terminal-close",
  "terminal-tab-pty",
  "terminal-tab-log",
  "workspace-open",
  "workspace-menu-button",
  "new-session",
  "theme-toggle",
  "sidebar-toggle",
  "tree-open",
  "environment-pill-sidebar",
  "environment-pill",
  "session-info-btn",
  "session-title",
  "permission-pill",
  "inspector-toggle",
  "inspector-close",
  "update-pill",
  "deck-workspace",
  "deck-branch",
  "model-button",
  "reasoning-pill",
  "artifacts-pill",
  "raw-config-save",
  "raw-config-system-open",
  "wordmark",
  "welcome-wordmark",
]);

async function auditScope(page, scopeSelector, label) {
  const report = await page.evaluate(
    ({ scopeSelector, wiredActions, wiredDataAttrs, wiredIds }) => {
      const scope = scopeSelector ? document.querySelector(scopeSelector) : document;
      if (!scope) return { error: `missing scope ${scopeSelector}`, count: 0, dead: [] };
      const actions = new Set(wiredActions);
      const attrs = new Set(wiredDataAttrs);
      const ids = new Set(wiredIds);
      const visible = (el) => {
        if (!el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false;
        const rect = el.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      };
      const controls = [...scope.querySelectorAll("button, a[href], [role='button']")].filter(visible);
      const dead = [];
      for (const el of controls) {
        const tag = el.tagName.toLowerCase();
        const text = (el.getAttribute("aria-label") || el.textContent || "").trim().slice(0, 60);
        const action = el.getAttribute("data-action");
        if (tag === "a") {
          const href = (el.getAttribute("href") || "").trim();
          if (href && href !== "#" && !href.toLowerCase().startsWith("javascript:")) continue;
          if (action && actions.has(action)) continue;
          dead.push({ tag, id: el.id, text, reason: "link without valid href/action", html: el.outerHTML.slice(0, 180) });
          continue;
        }
        if (action) {
          if (actions.has(action)) continue;
          dead.push({ tag, id: el.id, text, reason: `unknown data-action ${action}`, html: el.outerHTML.slice(0, 180) });
          continue;
        }
        let wired = false;
        for (const attr of attrs) {
          if (el.hasAttribute(attr)) {
            wired = true;
            break;
          }
        }
        if (!wired && el.id && ids.has(el.id)) wired = true;
        if (!wired && tag === "button" && el.getAttribute("type") === "submit" && el.closest("form")) {
          const form = el.closest("form");
          if (form.id || form.hasAttribute("data-rb-manual-form")) wired = true;
        }
        if (!wired && el.classList.contains("project-node-head")) wired = true;
        if (!wired && el.classList.contains("session-link")) wired = true;
        if (!wired && el.classList.contains("picker-item")) wired = true;
        if (!wired) {
          dead.push({ tag, id: el.id, text, reason: "no handler/href/action marker", html: el.outerHTML.slice(0, 180) });
        }
      }
      return { count: controls.length, dead };
    },
    {
      scopeSelector,
      wiredActions: [...WIRED_ACTIONS],
      wiredDataAttrs: [...WIRED_DATA_ATTRS],
      wiredIds: [...WIRED_IDS],
    },
  );
  expect(report.error, `${label}: ${report.error}`).toBeUndefined();
  expect(report.dead, `${label}: dead controls found`).toEqual([]);
  expect(report.count, `${label}: expected interactive controls in scope`).toBeGreaterThan(0);
}

async function openApp(page, scenario = "welcome") {
  await page.addInitScript(mockDaemon);
  await page.goto(`/?scenario=${scenario}`, { waitUntil: "networkidle" });
  await page.waitForTimeout(250);
}

test("every shell view and settings tab has zero dead controls", async ({ page }) => {
  await openApp(page);
  await auditScope(page, null, "chat view");

  for (const tab of ["schedules", "mcp", "plugins", "models", "memory"]) {
    await page.click(`#side-tabs [data-tab='${tab}']`);
    await page.waitForTimeout(250);
    await auditScope(page, null, `${tab} view`);
  }

  await page.click("#side-tabs [data-tab='settings']");
  await expect(page.locator("[data-shell-view='settings'] .settings-hub-nav")).toBeVisible();
  const sections = ["general", "appearance", "providers", "models", "mcp", "plugins", "skills", "connectors", "automations", "telemetry", "updates", "shortcuts", "about"];
  for (const section of sections) {
    await page.locator(`[data-shell-view='settings'] .settings-hub-nav [data-settings='${section}']`).click();
    await page.waitForTimeout(200);
    await expect(page.locator("#sidebar")).toBeVisible();
    await expect(page.locator("[data-shell-view='settings'] .settings-hub-nav")).toBeVisible();
    await expect(page.locator(`[data-shell-view='settings'] .settings-hub-nav [data-settings='${section}']`)).toHaveClass(/active/);
    await auditScope(page, "[data-shell-view='settings']", `settings/${section}`);
  }
});

test("provider wizard, updater, release notes, and bug-report dialogs have zero dead controls", async ({ page }) => {
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await openApp(page);
  await page.click("#side-tabs [data-tab='settings']");
  await expect(page.locator("[data-shell-view='settings'] .settings-hub-nav")).toBeVisible();

  await page.locator("[data-shell-view='settings'] .settings-hub-nav [data-settings='providers']").click();
  await page.locator("[data-shell-view='settings'] [data-action='open-provider-wizard']").first().click();
  await expect(page.locator("#modal-card .provider-wizard")).toBeVisible();
  await auditScope(page, "#modal-card", "provider wizard");
  await page.locator("#modal-card [data-wizard-close]").click();

  await page.locator("[data-shell-view='settings'] .settings-hub-nav [data-settings='about']").click();
  await page.locator("[data-shell-view='settings'] [data-action='about-report-bug']").click();
  await expect.poll(() => page.evaluate(() => (window.__FCODE_OPENED_URLS ?? []).length)).toBeGreaterThan(0);
  await expect(page.locator("#modal-card")).toBeHidden();

  await page.locator("[data-shell-view='settings'] .settings-hub-nav [data-settings='about']").click();
  await page.locator("[data-shell-view='settings'] [data-action='about-release-notes']").click();
  const notesModal = page.locator(".release-notes-modal .onboarding-card");
  await expect(notesModal).toBeVisible();
  await expect(notesModal.locator(".markdown-body h2").first()).toBeVisible();
  await expect
    .poll(() => notesModal.evaluate((el) => Number(getComputedStyle(el).opacity)))
    .toBe(1);
  await auditScope(page, ".release-notes-modal .onboarding-card", "release notes modal");
  await notesModal.locator("[data-release-notes-close]").click();

  await page.locator("[data-shell-view='settings'] [data-action='about-check-updates']").click();
  const updater = page.locator(".updater-modal .onboarding-card");
  await expect(updater).toBeVisible();
  await expect(updater.locator("[data-updater-card]")).toBeVisible();
  await expect
    .poll(() => updater.evaluate((el) => Number(getComputedStyle(el).opacity)))
    .toBe(1);
  await auditScope(page, ".updater-modal .onboarding-card", "updater modal");
  await updater.locator("[data-updater-close]").click();
});
