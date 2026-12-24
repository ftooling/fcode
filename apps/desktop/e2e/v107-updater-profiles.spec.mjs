// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// v1.0.7 Desktop coverage: update channel + background progress + restart,
// localized What's New, multi-window, contextual Report on GitHub.

import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

test.use({ viewport: { width: 1440, height: 900 } });

const SESSION_ID = "019b0000-0000-7000-8000-000000000001";

async function open(page, scenario = "chat", options = {}) {
  if (options.restore) {
    await page.addInitScript((restore) => {
      localStorage.setItem("fcode-mock-restore", JSON.stringify(restore));
    }, options.restore);
  }
  if (options.locale) {
    await page.addInitScript((locale) => {
      localStorage.setItem("fcode-mock-settings", JSON.stringify({ locale }));
    }, options.locale);
  }
  await page.addInitScript(mockDaemon);
  const query = new URLSearchParams({ scenario });
  if (options.session !== false) query.set("session", SESSION_ID);
  if (options.whatsnew) query.set("whatsnew", options.whatsnew);
  await page.goto(`/?${query.toString()}`, { waitUntil: "networkidle" });
}

test("background update progress, channel preference, and restart payload work in EN and TR", async ({ page }) => {
  await open(page, "update-progress", { session: false });
  const pill = page.locator("#update-pill");
  await expect(pill).toBeVisible();
  await expect(pill).toContainText("Downloading 42%");

  await page.click("#side-tabs [data-tab='settings']");
  await page.locator("[data-shell-view='settings'] [data-settings='updates']").click();
  const card = page.locator("[data-shell-view='settings'] [data-updater-card]");
  await expect(card).toBeVisible();
  await expect(card.locator("[data-update-progress]")).toBeVisible();

  const channel = card.locator("[data-update-channel]");
  await expect(channel).toHaveValue("stable");
  await channel.selectOption("rc");
  await expect.poll(() => page.evaluate(() => (window.__FCODE_SETTINGS_PATCHES ?? []).some((p) => p.update_channel === "rc"))).toBe(true);

  const auto = card.locator("[data-update-auto-download]");
  await expect(auto).toBeChecked();
  await auto.uncheck();
  await expect.poll(() => page.evaluate(() => (window.__FCODE_SETTINGS_PATCHES ?? []).some((p) => p.update_auto_download_enabled === false))).toBe(true);

  // Background progress polling climbs from 42% to a verified ready state.
  await expect(pill).toContainText("v1.5.0 ready · Restart", { timeout: 12_000 });
  await expect(card.locator("[data-update-restart]")).toBeVisible();

  // Switch to Turkish and verify the full ready label is not clipped.
  await page.locator("[data-shell-view='settings'] .settings-hub-nav [data-settings='general']").click();
  await page.locator("[data-shell-view='settings'] [data-set-locale='tr']").click();
  await expect(page.locator("html")).toHaveAttribute("lang", "tr");
  await page.click("#side-tabs [data-tab='sessions']");
  await expect(pill).toBeVisible();
  await expect(pill).toContainText("v1.5.0 hazır · Yeniden başlat");
  const clipReport = await pill.evaluate((el) => {
    const label = el.querySelector("#update-pill-label");
    return {
      labelScroll: label?.scrollWidth ?? 0,
      labelClient: label?.clientWidth ?? 0,
      textOverflow: label ? getComputedStyle(label).textOverflow : "",
      box: el.getBoundingClientRect().toJSON(),
      viewport: window.innerWidth,
    };
  });
  expect(clipReport.labelScroll).toBeLessThanOrEqual(clipReport.labelClient + 1);
  expect(clipReport.textOverflow).not.toBe("ellipsis");
  expect(clipReport.box.x + clipReport.box.width).toBeLessThanOrEqual(clipReport.viewport - 8);
  expect(await pill.getAttribute("title")).toBe("v1.5.0 sürümüne güncellemek için yeniden başlat");

  await pill.click();
  await expect.poll(() => page.evaluate(() => Number(window.__FCODE_UPDATE_RESTARTS ?? 0))).toBeGreaterThanOrEqual(1);
  await expect(page.locator("#toast")).toContainText("yeniden başlatılıyor");
  const payload = await page.evaluate(() => window.__FCODE_UPDATE_RESTART_PAYLOAD);
  expect(Array.isArray(payload.workspaces)).toBe(true);
  expect(payload.locale).toBe("tr");
  expect(typeof payload.theme).toBe("string");
  expect("active_session_id" in payload).toBe(true);
});

test("localized What's New opens after an upgrade and dismiss clears the launch marker", async ({ page }) => {
  await open(page, "whatsnew", { session: false, whatsnew: "1.0.6", restore: { just_updated_from: "1.0.6" } });
  const modal = page.locator(".whats-new-modal");
  await expect(modal).toBeVisible();
  await expect(modal.locator("#whats-new-heading")).toContainText("What's New in v1.0.7-rc.1");
  await expect(modal.locator(".whats-new-item").first()).toContainText("Isolated dev and RC profiles");
  await expect(modal.locator(".whats-new-list .whats-new-item")).toHaveCount(6);
  await expect(modal.locator("a[href*='github.com/ftooling/fcode/releases']")).toBeVisible();
  await modal.locator("[data-whats-new-close]").click();
  await expect(modal).toHaveCount(0);
  const restore = await page.evaluate(() => JSON.parse(localStorage.getItem("fcode-mock-restore") ?? "{}"));
  expect(restore.just_updated_from).toBeUndefined();

  await open(page, "whatsnew", { session: false, whatsnew: "1.0.6", locale: "tr", restore: { just_updated_from: "1.0.6" } });
  const turkish = page.locator(".whats-new-modal");
  await expect(turkish).toBeVisible();
  await expect(turkish.locator("#whats-new-heading")).toContainText("v1.0.7-rc.1 Yenilikleri");
  await expect(turkish.locator(".whats-new-item").first()).toContainText("İzole dev ve RC profilleri");
  await expect(turkish.locator("[data-whats-new-close]")).toContainText("Kapat");
  await turkish.locator("[data-whats-new-close]").click();
  await expect(turkish).toHaveCount(0);
});

test("multi-window opens from the palette and Ctrl+Shift+N with workspace/session state", async ({ page }) => {
  await open(page);
  await page.keyboard.press("Control+k");
  await expect(page.locator("#command-palette")).toBeVisible();
  await page.locator("#command-input").fill("New Window");
  await page.locator("#command-list .command-row").first().click();
  await expect.poll(() => page.evaluate(() => Number(window.__FCODE_NEW_WINDOWS ?? 0))).toBe(1);
  const route = await page.evaluate(() => window.__FCODE_LAST_NEW_WINDOW);
  expect(route.session_id).toBe(SESSION_ID);
  expect(typeof route.cwd).toBe("string");

  await page.keyboard.press("Control+Shift+N");
  await expect.poll(() => page.evaluate(() => Number(window.__FCODE_NEW_WINDOWS ?? 0))).toBe(2);
});

test("reportable error cards show Report on GitHub with scrubbed prefill; auth/network errors do not", async ({ page }) => {
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await open(page, "reportable-error");
  const card = page.locator(".error-card");
  await expect(card).toHaveCount(1);
  const report = card.locator("[data-action='report-error']");
  await expect(report).toBeVisible();
  await expect(report).toContainText("Report on GitHub");
  await report.click();
  const preview = page.locator("#modal-card pre.bug-report-preview");
  await expect(preview).toBeVisible();
  await expect(preview).toContainText("Error code: provider_response_parse");
  await expect(preview).toContainText("Version:");
  await expect(preview).toContainText("OS:");
  await expect(preview).toContainText("invalid provider response");
  const issueLink = page.locator("#modal-card a[data-report-open-issue]");
  await expect(issueLink).toHaveAttribute("href", /github\.com\/ftooling\/fcode\/issues\/new/);
  await page.locator("#modal-card [data-report-copy]").click();
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain("provider_response_parse");
  await page.locator("#modal-card [data-close-modal]").click();

  await open(page, "auth-error");
  await expect(page.locator(".error-card")).toHaveCount(1);
  await expect(page.locator(".error-card [data-action='report-error']")).toHaveCount(0);

  await open(page, "network-error");
  await expect(page.locator(".error-card")).toHaveCount(1);
  await expect(page.locator(".error-card [data-action='report-error']")).toHaveCount(0);
});

test("unhandled renderer error surfaces a dismissible reportable banner", async ({ page }) => {
  await open(page, "chat");
  await page.evaluate(() => {
    window.dispatchEvent(new ErrorEvent("error", { message: "uncaught renderer crash fixture" }));
  });
  const banner = page.locator("[data-report-error-banner]");
  await expect(banner).toBeVisible();
  await expect(banner.locator(".report-error-code")).toContainText("frontend_error");
  await expect(banner.locator("[data-action='report-error']")).toContainText("Report on GitHub");
  await banner.locator("[data-action='report-error']").click();
  await expect(page.locator("#modal-card pre.bug-report-preview")).toContainText("uncaught renderer crash fixture");
  await page.locator("#modal-card [data-close-modal]").click();
  await banner.locator("[data-action='dismiss-report-error']").click();
  await expect(page.locator("#report-error-slot")).toBeHidden();
});
