// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Update status surface for the Settings view and modal dialog.
//!
//! `renderUpdaterSection` returns markup for Settings → Updates;
//! `bindUpdaterSectionEvents` wires its actions to caller-provided callbacks.
//! `openUpdaterModal` mounts the same surface as a dialog. Callbacks own the
//! status/apply requests (including SHA256 verification).

import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import { pushManagedOverlay } from "../ui/overlay";
import { state } from "../state/store";
import type { UpdateStatus } from "../state/types";

type UpdateCallback = () => Promise<void>;

let sectionOnCheck: UpdateCallback = async () => {};
let sectionOnApply: UpdateCallback = async () => {};

function statusLabel(status: UpdateStatus["status"]): string {
  if (status === "up_to_date") return t("updater.upToDate");
  if (status === "update_available") return t("updater.available");
  if (status === "disabled") return t("updater.unavailable");
  return t("updater.unavailable");
}

function currentStatus(): UpdateStatus {
  return (
    state.updateStatus ?? {
      status: "unavailable",
      current_version: `v${state.version}`,
      update_available: false,
    }
  );
}

function releaseTag(status: UpdateStatus): string {
  const latest = status.latest_version ? String(status.latest_version) : "";
  return latest ? (latest.startsWith("v") ? latest : `v${latest}`) : "unknown";
}

export function renderUpdaterSection(onCheck: UpdateCallback, onApply: UpdateCallback): string {
  sectionOnCheck = onCheck;
  sectionOnApply = onApply;
  return updaterCardMarkup(currentStatus());
}

function updaterCardMarkup(status: UpdateStatus): string {
  const current = String(status.current_version || `v${state.version}`);
  const label = statusLabel(status.status);
  const canApply = status.status === "update_available" && status.update_available;
  const notes = status.notes_summary
    ? escapeHtml(status.notes_summary)
    : escapeHtml(t("updater.noNotes"));
  const releaseUrl = status.release_url ? String(status.release_url) : "";

  return `<div class="updater-card" data-updater-card>
    <div class="updater-head">
      <span class="updater-version">${escapeHtml(current)}</span>
      <span class="updater-status status-${escapeHtml(status.status)}">${escapeHtml(label)}</span>
    </div>
    <div class="updater-meta">
      <span>${escapeHtml(t("updater.running"))} <strong>${escapeHtml(current)}</strong></span>
      <span>${escapeHtml(t("updater.latest"))} <strong>${escapeHtml(releaseTag(status))}</strong></span>
      ${status.asset_name ? `<span>${escapeHtml(t("updater.asset"))} <code>${escapeHtml(status.asset_name)}</code></span>` : ""}
    </div>
    <p class="updater-notes">${notes}</p>
    ${releaseUrl ? `<a class="updater-release" href="${escapeHtml(releaseUrl)}" target="_blank" rel="noopener noreferrer">${escapeHtml(t("updater.viewNotes"))}</a>` : ""}
    <div class="updater-actions">
      <button type="button" class="ghost-button small" data-update-check>${escapeHtml(t("updater.checkNow"))}</button>
      <button type="button" class="primary-button small" data-update-apply${canApply ? "" : " disabled"}>${escapeHtml(t("updater.downloadVerify"))}</button>
    </div>
  </div>`;
}

function bindCard(card: HTMLElement, onCheck: UpdateCallback, onApply: UpdateCallback): void {
  card.querySelector<HTMLElement>("[data-update-check]")?.addEventListener("click", () => {
    void onCheck();
  });
  card.querySelector<HTMLElement>("[data-update-apply]")?.addEventListener("click", () => {
    void onApply();
  });
}

/** Wire the buttons emitted by `renderUpdaterSection` inside `root`. */
export function bindUpdaterSectionEvents(root: HTMLElement): void {
  const card = root.querySelector<HTMLElement>("[data-updater-card]") ?? root;
  bindCard(card, sectionOnCheck, sectionOnApply);
}

export function openUpdaterModal(onCheck: UpdateCallback, onApply: UpdateCallback): void {
  document.querySelectorAll<HTMLElement>(".updater-modal").forEach((node) => node.remove());

  const overlay = document.createElement("div");
  overlay.className = "onboarding-modal updater-modal";
  overlay.setAttribute("role", "dialog");
  overlay.setAttribute("aria-modal", "true");
  overlay.setAttribute("aria-label", t("updater.modalTitle"));

  const card = document.createElement("div");
  card.className = "onboarding-card";
  overlay.appendChild(card);
  card.innerHTML = `<header class="onboarding-header">
      <div class="onboarding-brand">fcode</div>
      <h2>${escapeHtml(t("updater.modalTitle"))}</h2>
      <p>${escapeHtml(t("updater.modalDesc"))}</p>
    </header>
    <section class="onboarding-body" data-updater-body>${updaterCardMarkup(currentStatus())}</section>
    <footer class="onboarding-footer">
      <span class="import-muted">${escapeHtml(t("updater.privacyNote"))}</span>
      <button type="button" class="ghost-button small" data-updater-close>${escapeHtml(t("common.close"))}</button>
    </footer>`;
  document.body.appendChild(overlay);
  const layer = pushManagedOverlay(overlay, {
    dialog: card,
    initialFocus: card.querySelector<HTMLElement>("[data-update-check], [data-updater-close], button"),
  });

  const body = card.querySelector<HTMLElement>("[data-updater-body]");
  const bind = (target: HTMLElement) => {
    target.querySelector<HTMLElement>("[data-update-check]")?.addEventListener("click", () => {
      void (async () => {
        await onCheck();
        refresh();
      })();
    });
    target.querySelector<HTMLElement>("[data-update-apply]")?.addEventListener("click", () => {
      void (async () => {
        await onApply();
        refresh();
      })();
    });
  };

  const refresh = () => {
    if (!body) return;
    body.innerHTML = updaterCardMarkup(currentStatus());
    const refreshed = body.querySelector<HTMLElement>("[data-updater-card]");
    if (refreshed) bind(refreshed);
  };

  const initial = card.querySelector<HTMLElement>("[data-updater-card]");
  if (initial) bind(initial);
  card.querySelector<HTMLElement>("[data-updater-close]")?.addEventListener("click", () => {
    layer.close();
  });
  overlay.addEventListener("click", (event) => {
    if (event.target === overlay) layer.close();
  });
}
