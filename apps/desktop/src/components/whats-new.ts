// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Localized post-update "What's New" view.
//!
//! Structured highlights are bundled for the current release line in EN/TR
//! through the i18n tables; other versions fall back to the remote GitHub
//! release notes fetched by the updater, with a link to the full release page.

import { getLocale, t } from "../i18n";
import { escapeHtml, markdown } from "../lib/format";
import { pushManagedOverlay } from "../ui/overlay";
import { state } from "../state/store";

interface Highlight {
  title: string;
  body: string;
}

const V107_KEYS = ["profiles", "updater", "windows", "whatsnew", "report", "sandbox"] as const;

export function normalizeVersion(value: string | null | undefined): string {
  return String(value ?? "").trim().replace(/^v/i, "");
}

export function highlightsForVersion(version: string): Highlight[] {
  const normalized = normalizeVersion(version);
  if (normalized.startsWith("1.0.7")) {
    return V107_KEYS.map((key) => ({
      title: t(`whatsnew.v107.${key}.title`),
      body: t(`whatsnew.v107.${key}.body`),
    }));
  }
  return [];
}

function releaseUrlFor(version: string): string {
  const fromStatus = state.updateStatus?.release_url ? String(state.updateStatus.release_url) : "";
  if (fromStatus) return fromStatus;
  const normalized = normalizeVersion(version);
  return normalized
    ? `https://github.com/ftooling/fcode/releases/tag/v${normalized}`
    : "https://github.com/ftooling/fcode/releases";
}

export interface WhatsNewOptions {
  version?: string;
  remoteNotes?: string;
  releaseUrl?: string;
  onDismiss?: () => void;
  onOpenRelease?: () => void;
}

/** Open the VS Code-style, dismissible What's New view. */
export function openWhatsNew(options: WhatsNewOptions = {}): void {
  const version = normalizeVersion(options.version ?? state.version) || String(state.version);
  const highlights = highlightsForVersion(version);
  const remoteNotes = String(options.remoteNotes ?? state.updateStatus?.notes ?? "").trim();
  const releaseUrl = options.releaseUrl || releaseUrlFor(version);
  const headingId = "whats-new-heading";

  document.querySelectorAll<HTMLElement>(".whats-new-modal").forEach((node) => node.remove());
  const overlay = document.createElement("div");
  overlay.className = "onboarding-modal whats-new-modal";
  overlay.setAttribute("role", "dialog");
  overlay.setAttribute("aria-modal", "true");
  overlay.setAttribute("aria-labelledby", headingId);
  overlay.dataset.locale = getLocale();
  const card = document.createElement("div");
  card.className = "onboarding-card whats-new-card";
  overlay.appendChild(card);

  const body = highlights.length > 0
    ? `<ol class="whats-new-list">${highlights
        .map(
          (item, index) => `<li class="whats-new-item">
            <span class="whats-new-index mono-tag">${String(index + 1).padStart(2, "0")}</span>
            <div>
              <h3>${escapeHtml(item.title)}</h3>
              <p>${escapeHtml(item.body)}</p>
            </div>
          </li>`,
        )
        .join("")}</ol>`
    : remoteNotes
      ? `<p class="whats-new-remote-note">${escapeHtml(t("whatsnew.remoteFallback"))}</p><div class="whats-new-remote markdown-body">${markdown(remoteNotes)}</div>`
      : `<p class="whats-new-remote-note">${escapeHtml(t("updater.noNotes"))}</p>`;

  card.innerHTML = `<header class="onboarding-header">
      <div class="onboarding-brand">fcode</div>
      <span class="status-stamp whats-new-version">v${escapeHtml(version)}</span>
      <h2 id="${headingId}" tabindex="-1">${escapeHtml(t("whatsnew.title", { version: `v${version}` }))}</h2>
      <p>${escapeHtml(t("whatsnew.subtitle"))}</p>
    </header>
    <section class="onboarding-body whats-new-scroll" tabindex="0" aria-label="${escapeHtml(t("whatsnew.title", { version: `v${version}` }))}">${body}</section>
    <footer class="onboarding-footer">
      <a class="ghost-button small" href="${escapeHtml(releaseUrl)}" target="_blank" rel="noopener noreferrer" data-external-link="1">${escapeHtml(t("whatsnew.fullNotes"))}</a>
      <button type="button" class="primary-button small" data-whats-new-close>${escapeHtml(t("whatsnew.dismiss"))}</button>
    </footer>`;
  document.body.appendChild(overlay);

  let dismissed = false;
  const dismiss = () => {
    if (dismissed) return;
    dismissed = true;
    layer.close();
    options.onDismiss?.();
  };
  const layer = pushManagedOverlay(overlay, {
    dialog: card,
    initialFocus: card.querySelector<HTMLElement>(`#${headingId}`),
  });
  card.querySelector<HTMLElement>("[data-whats-new-close]")?.addEventListener("click", dismiss);
  overlay.addEventListener("click", (event) => {
    if (event.target === overlay) dismiss();
  });
}

/**
 * Compare the persisted previous version with the running version and open
 * What's New once after an upgrade. Returns true when the view opened.
 */
export function maybeOpenWhatsNewAfterUpgrade(
  previousVersion: string | null | undefined,
  onDismiss?: () => void,
): boolean {
  const previous = normalizeVersion(previousVersion);
  const current = normalizeVersion(state.version);
  if (!previous || !current || previous === current) return false;
  openWhatsNew({ version: current, onDismiss });
  return true;
}
