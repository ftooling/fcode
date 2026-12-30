// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Regression coverage for list rows that used to grow fixed-height notes over
// their neighbours: provider catalog, settings providers, models, MCP and
// extension cards. Every row must stay inside its list and every pair of rows
// must stay disjoint at desktop widths in both supported locales.

import { readFileSync } from "node:fs";
import { test, expect } from "playwright/test";
import { mockDaemon } from "./mock-daemon.mjs";

const WIDTHS = [900, 1280, 1680];
const LOCALES = ["en", "tr"];
const LOCALE_TABLES = Object.fromEntries(
  LOCALES.map((locale) => [
    locale,
    JSON.parse(readFileSync(new URL(`../src/i18n/${locale}.json`, import.meta.url), "utf8")),
  ]),
);

async function openDesktop(page, width, locale) {
  await page.setViewportSize({ width, height: 1000 });
  await page.addInitScript((value) => {
    localStorage.setItem("fcode-theme", "dark");
    localStorage.setItem("fcode-locale", value);
    localStorage.setItem("fcode-onboarding-done", "1");
    localStorage.setItem(
      "fcode-mock-settings",
      JSON.stringify({ theme: "dark", locale: value, onboarding_completed: true, formal_mascot: false }),
    );
  }, locale);
  await page.addInitScript(mockDaemon);
  await page.goto("/?scenario=welcome", { waitUntil: "networkidle" });
  await page.waitForTimeout(300);
}

async function auditList(page, label, listSelector, rowSelector, containerSelector = "") {
  const report = await page.evaluate(({ listSelector, rowSelector, containerSelector }) => {
    const problems = [];
    const lists = [...document.querySelectorAll(listSelector)].filter((list) => list.getClientRects().length > 0);
    if (lists.length === 0) problems.push(`${listSelector} is missing`);
    const container = containerSelector ? document.querySelector(containerSelector) : null;
    const containerRect = container?.getBoundingClientRect() ?? null;
    if (container && container.scrollWidth > container.clientWidth + 1) {
      problems.push(`container ${containerSelector} scrollWidth ${container.scrollWidth} > clientWidth ${container.clientWidth}`);
    }
    for (const [listIndex, list] of lists.entries()) {
      const listRect = list.getBoundingClientRect();
      if (list.scrollWidth > list.clientWidth + 1) {
        problems.push(`list ${listIndex} scrollWidth ${list.scrollWidth} > clientWidth ${list.clientWidth}`);
      }
      if (containerRect && (listRect.left < containerRect.left - 1 || listRect.right > containerRect.right + 1)) {
        problems.push(`list ${listIndex} extends outside ${containerSelector}`);
      }
      const rows = [...list.querySelectorAll(rowSelector)].filter((row) => row.getClientRects().length > 0);
      const rects = rows.map((row) => row.getBoundingClientRect());
      for (const [rowIndex, row] of rows.entries()) {
        const rect = rects[rowIndex];
        if (rect.left < listRect.left - 1 || rect.right > listRect.right + 1) {
          problems.push(`row ${rowIndex} is wider than list ${listIndex}`);
        }
        if (row.scrollWidth > row.clientWidth + 1) {
          problems.push(`row ${rowIndex} scrollWidth ${row.scrollWidth} > clientWidth ${row.clientWidth}`);
        }
        if (row.scrollHeight > row.clientHeight + 1) {
          problems.push(`row ${rowIndex} scrollHeight ${row.scrollHeight} > clientHeight ${row.clientHeight}`);
        }
      }
      for (let a = 0; a < rects.length; a += 1) {
        for (let b = a + 1; b < rects.length; b += 1) {
          const dx = Math.min(rects[a].right, rects[b].right) - Math.max(rects[a].left, rects[b].left);
          const dy = Math.min(rects[a].bottom, rects[b].bottom) - Math.max(rects[a].top, rects[b].top);
          if (dx > 1 && dy > 1) problems.push(`rows ${a} and ${b} overlap in list ${listIndex}`);
        }
      }
    }
    return problems;
  }, { listSelector, rowSelector, containerSelector });
  expect(report, `${label}: ${listSelector}`).toEqual([]);
}

for (const width of WIDTHS) {
  for (const locale of LOCALES) {
    test(`list rows stay inside their lists at ${width}px (${locale})`, async ({ page }) => {
      await openDesktop(page, width, locale);
      const settings = page.locator("[data-shell-view='settings']");

      await page.click("#side-tabs [data-tab='settings']");
      await settings.locator(".settings-hub-nav [data-settings='providers']").click();
      await expect(settings.locator(".provider-list")).toBeVisible();
      await auditList(page, "provider rows", ".provider-list", ".provider-row", "[data-shell-view='settings'] .settings-hub-pane");

      await page.evaluate(() => {
        document.querySelectorAll(".provider-list .provider-row").forEach((row, index) => {
          const name = row.querySelector("strong");
          const meta = row.querySelector(".meta");
          if (index === 0 && name) {
            name.textContent = "Provider With A Very Long Unbreakable Name_abcdefghijklmnopqrstuvwxyz0123456789";
          }
          if (meta) {
            meta.textContent = "https://gateway.example.com/very/long/note/that/could/overflow/the/provider/row/without/wrapping"
              + (index === 0 ? "/unbreakable_token_without_any_spaces_abcdefghijklmnopqrstuvwxyz0123456789" : "");
          }
        });
      });
      await auditList(page, "provider rows with long notes", ".provider-list", ".provider-row", "[data-shell-view='settings'] .settings-hub-pane");

      await settings.locator("[data-action='open-provider-wizard']").first().click();
      const wizard = page.locator("#modal-card .provider-wizard");
      await expect(wizard).toBeVisible();
      await expect(wizard.locator("h2")).toHaveText(LOCALE_TABLES[locale]["wizard.step1Title"]);
      await auditList(page, "provider catalog", ".provider-catalog-list", ".provider-catalog-item", "#modal-card");
      const catalogDetails = await page.evaluate(() => {
        const items = [...document.querySelectorAll(".provider-catalog-item")];
        const bedrock = document.querySelector("[data-wizard-preset='amazon-bedrock']");
        if (!bedrock) return { error: "amazon-bedrock row missing" };
        const name = bedrock.querySelector(".provider-catalog-name");
        const reason = bedrock.querySelector(".provider-catalog-reason");
        if (!name || !reason) return { error: "bedrock name or reason missing" };
        const nameRect = name.getBoundingClientRect();
        const reasonRect = reason.getBoundingClientRect();
        const order = [...bedrock.children].map((child) => child.className);
        const lists = [...document.querySelectorAll(".provider-catalog-list")];
        const uniformWidths = lists.every((list) => {
          const listWidth = list.getBoundingClientRect().width;
          return [...list.querySelectorAll(".provider-catalog-item")].every((item) =>
            Math.abs(item.getBoundingClientRect().width - listWidth) <= 1);
        });
        const unsupportedLast = lists.every((list) => {
          const flags = [...list.querySelectorAll(".provider-catalog-item")]
            .map((item) => item.dataset.providerSupported === "0");
          const firstUnsupported = flags.indexOf(true);
          const lastSupported = flags.lastIndexOf(false);
          return firstUnsupported === -1 || lastSupported === -1 || lastSupported < firstUnsupported;
        });
        const names = [...document.querySelectorAll(".provider-catalog-name")].map((el) => el.textContent.trim());
        return {
          order,
          hint: bedrock.querySelector(".provider-catalog-hint")?.textContent.trim(),
          reason: reason.textContent.trim(),
          reasonBelowName: reasonRect.top >= nameRect.bottom - 1,
          reasonInsideRow: reasonRect.bottom <= bedrock.getBoundingClientRect().bottom + 1,
          reasonLeftAligned: Math.abs(reasonRect.left - nameRect.left) <= 1,
          reasonOneLine: reasonRect.height <= 20,
          wireBadgesInRows: document.querySelectorAll(".provider-catalog-item .wire-badge").length,
          missingHints: items.filter((item) => !item.querySelector(".provider-catalog-hint")).length,
          missingStates: items.filter((item) => !item.querySelector(".provider-catalog-state")).length,
          duplicateNames: names.length - new Set(names).size,
          uniformWidths,
          unsupportedLast,
          flexOrderPreserved: items.every((item) =>
            [...item.children].every((child) => getComputedStyle(child).order === "0")),
        };
      });
      expect(catalogDetails.error, "catalog details").toBeUndefined();
      expect(catalogDetails.order[0]).toContain("provider-catalog-name");
      expect(catalogDetails.order[1]).toContain("provider-catalog-hint");
      expect(catalogDetails.order[2]).toContain("provider-catalog-state");
      expect(catalogDetails.order[2]).toContain("auth-unsupported");
      expect(catalogDetails.order.at(-1)).toBe("provider-catalog-reason");
      expect(catalogDetails.reasonBelowName, "bedrock reason wraps below its name").toBe(true);
      expect(catalogDetails.reasonInsideRow, "bedrock reason stays inside its row").toBe(true);
      expect(catalogDetails.reasonLeftAligned, "bedrock reason aligns with the name").toBe(true);
      expect(catalogDetails.reasonOneLine, "bedrock reason fits on one line").toBe(true);
      expect(catalogDetails.wireBadgesInRows, "no wire badges in catalog rows").toBe(0);
      expect(catalogDetails.missingHints, "every catalog row has a hint").toBe(0);
      expect(catalogDetails.missingStates, "every catalog row has a state").toBe(0);
      expect(catalogDetails.duplicateNames, "catalog names are distinct").toBe(0);
      expect(catalogDetails.uniformWidths, "catalog rows fill their list width").toBe(true);
      expect(catalogDetails.unsupportedLast, "unavailable providers sort last").toBe(true);
      expect(catalogDetails.flexOrderPreserved, "row cells keep DOM order").toBe(true);
      expect(catalogDetails.hint).toBe(LOCALE_TABLES[locale]["wizard.hintSignIn"]);

      // A long localized reason must ellipsize on one clean line, never wrap.
      const longReason = await page.evaluate(() => {
        const bedrock = document.querySelector("[data-wizard-preset='amazon-bedrock']");
        const reason = bedrock?.querySelector(".provider-catalog-reason");
        if (!bedrock || !reason) return { error: "bedrock reason missing" };
        reason.textContent = "A very long localized unavailable reason that must ellipsize ".repeat(8);
        const style = getComputedStyle(reason);
        return {
          oneLine: reason.getBoundingClientRect().height <= 20,
          nowrap: style.whiteSpace === "nowrap",
          ellipsis: style.textOverflow === "ellipsis",
          clipped: reason.scrollWidth > reason.clientWidth,
          rowFits: bedrock.scrollWidth <= bedrock.clientWidth + 1,
        };
      });
      expect(longReason.error, "long reason probe").toBeUndefined();
      expect(longReason.oneLine, "long reason stays on one line").toBe(true);
      expect(longReason.nowrap, "long reason never wraps").toBe(true);
      expect(longReason.ellipsis, "long reason ellipsizes").toBe(true);
      expect(longReason.clipped, "long reason is truncated").toBe(true);
      expect(longReason.rowFits, "row keeps its width with a long reason").toBe(true);
      await auditList(page, "provider catalog with long reason", ".provider-catalog-list", ".provider-catalog-item", "#modal-card");
      expect(catalogDetails.reason).toBe(LOCALE_TABLES[locale]["wizard.reasonBedrock"]);
      await page.locator("#modal-card [data-wizard-close]").click();
      await expect(wizard).toBeHidden();

      await settings.locator(".settings-hub-nav [data-settings='models']").click();
      await expect(settings.locator(".models-list").first()).toBeVisible();
      await page.evaluate(() => {
        document.querySelectorAll(".models-list .model-catalog-row").forEach((row, index) => {
          if (index === 0) {
            const sub = row.querySelector(".model-row-sub");
            if (sub) {
              const badge = document.createElement("span");
              badge.className = "badge";
              badge.textContent = "a-very-long-capability-note-that-should-wrap-or-not-overflow-the-row-abcdefghijklmnopqrstuvwxyz";
              sub.appendChild(badge);
            }
          }
          if (index === 1) {
            const name = row.querySelector(".model-row-name strong");
            if (name) name.textContent = "a-very-long-model-name-without-any-spaces-abcdefghijklmnopqrstuvwxyz0123456789";
          }
        });
      });
      await auditList(page, "model rows with long notes", ".models-list", ".model-catalog-row", "[data-shell-view='settings'] .settings-hub-pane");

      await settings.locator(".settings-hub-nav [data-settings='mcp']").click();
      await expect(settings.locator(".mcp-server-list")).toBeVisible();
      await page.evaluate(() => {
        document.querySelectorAll(".mcp-server-list .mcp-server-card").forEach((card, index) => {
          if (index === 0) {
            const name = card.querySelector(".name");
            if (name) {
              const dot = name.querySelector(".status-dot");
              name.textContent = "";
              if (dot) name.appendChild(dot);
              name.append("very-long-mcp-server-name-without-spaces-abcdefghijklmnopqrstuvwxyz0123456789");
            }
          }
          if (index === 1) {
            const meta = card.querySelector(".meta");
            if (meta) {
              meta.textContent = "global · https://mcp.example.com/very/long/note/that/could/overflow/the/mcp/row/without/wrapping"
                + "/unbreakable_token_without_spaces_abcdefghijklmnopqrstuvwxyz0123456789";
            }
          }
          if (index === 2) {
            const actions = card.querySelector(".row-actions");
            if (actions) {
              const badge = document.createElement("span");
              badge.className = "badge";
              badge.textContent = "a-very-long-action-note-without-spaces-abcdefghijklmnopqrstuvwxyz0123456789";
              actions.appendChild(badge);
            }
          }
        });
      });
      await auditList(page, "mcp rows with long notes", ".mcp-server-list", ".mcp-server-card", "[data-shell-view='settings'] .settings-hub-pane");

      for (const section of ["plugins", "skills"]) {
        await settings.locator(`.settings-hub-nav [data-settings='${section}']`).click();
        await expect(settings.locator(".hub-plugins .plugin-list")).toBeVisible();
        const missingTargets = await page.evaluate((sectionName) => {
          const root = document.querySelector(`[data-plugins-section='${sectionName}']`);
          if (!root) return ["section"];
          const missing = [];
          const note = root.querySelector(".plugin-card > .meta:not(.plugin-path)");
          if (note) {
            note.textContent = "This is a very long extension note that should wrap cleanly inside its own card without extending past the list edge "
              + "abcdefghijklmnopqrstuvwxyz0123456789".repeat(2)
              + " unbreakable_token_without_spaces_abcdefghijklmnopqrstuvwxyz0123456789";
          } else {
            missing.push("note");
          }
          const title = root.querySelector(".plugin-card-title strong");
          if (title) {
            title.textContent = "very-long-extension-name-without-any-spaces-abcdefghijklmnopqrstuvwxyz0123456789";
          } else {
            missing.push("name");
          }
          if (sectionName === "plugins") {
            const meta = root.querySelector(".plugin-card-meta");
            if (meta) {
              const badge = document.createElement("span");
              badge.className = "badge";
              badge.textContent = "a-very-long-capability-without-spaces-abcdefghijklmnopqrstuvwxyz0123456789";
              meta.appendChild(badge);
            } else {
              missing.push("capability badge");
            }
          }
          const path = root.querySelector(".plugin-path");
          if (path) {
            path.textContent = "/very/long/path/that/should/not/overflow/the/extension/card/abcdefghijklmnopqrstuvwxyz0123456789/"
              + "segment/".repeat(15);
          } else {
            missing.push("path");
          }
          return missing;
        }, section);
        expect(missingTargets, `${section} stress targets`).toEqual([]);
        await auditList(
          page,
          `${section} cards with long notes`,
          ".hub-plugins .plugin-list",
          ".plugin-card",
          "[data-shell-view='settings'] .settings-hub-pane",
        );
      }
    });
  }
}
