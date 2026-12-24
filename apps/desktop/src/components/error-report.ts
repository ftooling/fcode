// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Contextual "Report on GitHub" preview modal and reportable error banner.
//!
//! The report body is built by the daemon's PII-scrubbed
//! `/api/v1/telemetry/bug-report` endpoint before it is shown, copied, or
//! opened as a pre-filled GitHub issue.

import { apiPost, openExternalUrl } from "../api/client";
import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import {
  buildReportNotes,
  classifyErrorForReport,
  contextualReportTitle,
  type ErrorClassification,
  type ReportableErrorInput,
} from "../lib/error-reporting";
import { showModal } from "./modals";

let lastBannerSignature = "";

function reportPreviewHtml(payload: {
  title?: string;
  markdown?: string;
  github_url?: string;
}): string {
  const markdown = String(payload.markdown ?? "");
  const githubUrl = String(payload.github_url ?? "");
  const preview = markdown.length > 4000 ? `${markdown.slice(0, 4000)}\n…` : markdown;
  return `<h2>${escapeHtml(t("report.title"))}</h2>
    <p>${escapeHtml(t("report.desc"))}</p>
    <pre class="bug-report-preview" data-markdown="${escapeHtml(markdown)}">${escapeHtml(preview || "No bug report body was returned.")}</pre>
    <div class="modal-actions">
      ${githubUrl ? `<a class="primary-button" href="${escapeHtml(githubUrl)}" target="_blank" rel="noopener noreferrer" data-report-open-issue="1">${escapeHtml(t("report.openIssue"))}</a>` : ""}
      <button type="button" class="ghost-button" data-report-copy="1">${escapeHtml(t("report.copy"))}</button>
      <button type="button" class="primary-button" data-close-modal="1">${escapeHtml(t("common.close"))}</button>
    </div>`;
}

function wireReportModal(copyLabel: boolean): void {
  const card =
    document.querySelector<HTMLElement>("#modal-nested:not([hidden]) #modal-nested-card") ??
    document.querySelector<HTMLElement>("#modal-card");
  if (!card) return;
  card.querySelector<HTMLElement>("[data-report-copy]")?.addEventListener("click", async () => {
    const markdown = card.querySelector<HTMLElement>("pre.bug-report-preview")?.dataset.markdown ?? "";
    try {
      await navigator.clipboard?.writeText(markdown);
      if (copyLabel) {
        const button = card.querySelector<HTMLElement>("[data-report-copy]");
        if (button) button.textContent = t("telemetry.issueCopied");
      }
    } catch {
      // Clipboard may be unavailable in hardened contexts; the preview stays visible.
    }
  });
  const openIssue = card.querySelector<HTMLAnchorElement>("a[data-report-open-issue]");
  openIssue?.addEventListener("click", (event) => {
    const href = openIssue.getAttribute("href") ?? "";
    if (!href) return;
    event.preventDefault();
    void openExternalUrl(href);
  });
}

/** Open the PII-scrubbed bug report preview modal with optional prefill. */
export async function openBugReportPreview(
  options: { title?: string; notes?: string; classification?: ErrorClassification } = {},
): Promise<void> {
  try {
    const res = await apiPost<{ title?: string; markdown?: string; github_url?: string }>(
      "/api/v1/telemetry/bug-report",
      {
        title: options.title ?? null,
        notes: options.notes ?? null,
      },
    );
    showModal(reportPreviewHtml(res));
    wireReportModal(Boolean(options.title || options.classification));
  } catch (error) {
    showModal(
      `<h2>${escapeHtml(t("report.title"))}</h2><p>${escapeHtml(t("report.failed"))}</p><pre class="bug-report-preview">${escapeHtml(String(error))}</pre><div class="modal-actions"><button type="button" class="primary-button" data-close-modal="1">${escapeHtml(t("common.close"))}</button></div>`,
    );
  }
}

/** Open the preview modal for a reportable error input. */
export async function openContextualErrorReport(input: ReportableErrorInput): Promise<boolean> {
  const classification = classifyErrorForReport(input);
  if (!classification.reportable) return false;
  await openBugReportPreview({
    title: contextualReportTitle(classification),
    notes: buildReportNotes(input, classification),
    classification,
  });
  return true;
}

/**
 * Render or update the dismissible reportable-error banner. Returns true only
 * when the error is reportable and the banner was surfaced.
 */
export function surfaceReportableError(input: ReportableErrorInput): boolean {
  const classification = classifyErrorForReport(input);
  if (!classification.reportable) return false;
  const slot = document.querySelector<HTMLElement>("#report-error-slot");
  if (!slot) return false;
  const message = String(input.message ?? "").trim() || t("error.generic");
  const details = String(input.details ?? "").trim();
  const signature = `${classification.code}:${message}`;
  if (lastBannerSignature === signature && !slot.hidden) return true;
  lastBannerSignature = signature;
  slot.hidden = false;
  slot.innerHTML = `<div class="report-error-banner" role="alert" data-report-error-banner>
    <div class="report-error-copy">
      <span class="report-error-code mono-tag">${escapeHtml(classification.code)}</span>
      <span class="report-error-message">${escapeHtml(message)}</span>
    </div>
    <div class="report-error-actions">
      <button type="button" class="ghost-button small" data-action="report-error" data-error-code="${escapeHtml(classification.code)}" data-error-message="${escapeHtml(message)}" data-error-details="${escapeHtml(details.slice(0, 4000))}">${escapeHtml(t("report.button"))}</button>
      <button type="button" class="icon-button small" data-action="dismiss-report-error" aria-label="${escapeHtml(t("report.dismiss"))}" title="${escapeHtml(t("report.dismiss"))}">×</button>
    </div>
  </div>`;
  return true;
}

export function dismissReportErrorBanner(): void {
  lastBannerSignature = "";
  const slot = document.querySelector<HTMLElement>("#report-error-slot");
  if (!slot) return;
  slot.hidden = true;
  slot.innerHTML = "";
}

export function reportErrorButtonMarkup(input: ReportableErrorInput): string {
  const classification = classifyErrorForReport(input);
  if (!classification.reportable) return "";
  const message = String(input.message ?? "").trim();
  const details = String(input.details ?? "").trim();
  const encoded = `data-error-code="${escapeHtml(classification.code)}" data-error-message="${escapeHtml(message)}" data-error-details="${escapeHtml(details.slice(0, 4000))}"`;
  return `<button type="button" class="ghost-button small report-github-button" data-action="report-error" ${encoded}>${escapeHtml(t("report.button"))}</button>`;
}
