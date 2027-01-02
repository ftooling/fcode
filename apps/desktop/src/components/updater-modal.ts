// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Update status surface for the Settings view and modal dialog.
//!
//! Release notes are rendered through the shared safe Markdown renderer and
//! can be opened in a dedicated in-app viewer. External links route through
//! the host opener bridge so they work on Windows, Linux, and macOS.

import { t } from "../i18n";
import { escapeHtml, markdown } from "../lib/format";
import { pushManagedOverlay } from "../ui/overlay";
import { state } from "../state/store";
import type { UpdateStatus } from "../state/types";
import { fetchUpdateStatus, patchSettings, restartToUpdate } from "../state/actions-settings";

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

export function releaseNotesMarkdown(status: UpdateStatus): string {
  const notes = String(status.notes ?? "").trim();
  if (notes) return notes;
  const summary = String(status.notes_summary ?? "").trim();
  return summary || t("updater.noNotes");
}

export function renderReleaseNotesMarkup(status: UpdateStatus): string {
  const releaseUrl = status.release_url ? String(status.release_url) : "";
  return `<div class="release-notes-body markdown-body" data-release-notes-body>${markdown(releaseNotesMarkdown(status))}</div>
    ${releaseUrl ? `<div class="release-notes-actions"><a class="ghost-button small" href="${escapeHtml(releaseUrl)}" target="_blank" rel="noopener noreferrer" data-external-link="1">${escapeHtml(t("updater.openOnGitHub"))}</a></div>` : ""}`;
}

export function openReleaseNotesModal(status: UpdateStatus = currentStatus()): void {
  document.querySelectorAll<HTMLElement>(".release-notes-modal").forEach((node) => node.remove());
  const overlay = document.createElement("div");
  overlay.className = "onboarding-modal release-notes-modal";
  overlay.setAttribute("role", "dialog");
  overlay.setAttribute("aria-modal", "true");
  overlay.setAttribute("aria-label", `${t("updater.notesTitle")} · ${releaseTag(status)}`);
  const card = document.createElement("div");
  card.className = "onboarding-card release-notes-card";
  overlay.appendChild(card);
  card.innerHTML = `<header class="onboarding-header">
      <div class="onboarding-brand">fcode</div>
      <h2 tabindex="-1" data-release-notes-heading>${escapeHtml(t("updater.notesTitle"))} · ${escapeHtml(releaseTag(status))}</h2>
      <p>${escapeHtml(t("updater.modalDesc"))}</p>
    </header>
    <section class="onboarding-body release-notes-scroll" tabindex="0" aria-label="${escapeHtml(t("updater.notesTitle"))}">${renderReleaseNotesMarkup(status)}</section>
    <footer class="onboarding-footer">
      <span class="import-muted">${escapeHtml(t("updater.privacyNote"))}</span>
      <button type="button" class="ghost-button small" data-release-notes-close>${escapeHtml(t("common.close"))}</button>
    </footer>`;
  document.body.appendChild(overlay);
  const layer = pushManagedOverlay(overlay, {
    dialog: card,
    initialFocus: card.querySelector<HTMLElement>("[data-release-notes-heading]"),
  });
  card.querySelector<HTMLElement>("[data-release-notes-close]")?.addEventListener("click", () => layer.close());
  overlay.addEventListener("click", (event) => {
    if (event.target === overlay) layer.close();
  });
}

export function renderUpdaterSection(onCheck: UpdateCallback, onApply: UpdateCallback): string {
  sectionOnCheck = onCheck;
  sectionOnApply = onApply;
  return updaterCardMarkup(currentStatus());
}

function updaterProgressMarkup(): string {
  const progress = state.updateProgress;
  if (!progress || progress.phase === "idle" || progress.phase === "checking") return "";
  const percent = Math.max(0, Math.min(100, Math.round(Number(progress.percent ?? 0))));
  if (progress.phase === "downloading") {
    return `<div class="updater-progress" data-update-progress data-phase="downloading">
      <div class="updater-progress-head">
        <span>${escapeHtml(t("updater.downloading", { percent }))}</span>
        <strong>${percent}%</strong>
      </div>
      <div class="updater-progress-track" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${percent}">
        <div class="updater-progress-fill" style="width:${percent}%"></div>
      </div>
    </div>`;
  }
  if (progress.phase === "ready_to_restart") {
    return `<div class="updater-progress" data-update-progress data-phase="ready_to_restart">
      <div class="updater-progress-head">
        <span>${escapeHtml(t("updater.readyToRestart"))}</span>
        <strong>100%</strong>
      </div>
      <div class="updater-progress-track" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="100">
        <div class="updater-progress-fill" style="width:100%"></div>
      </div>
    </div>`;
  }
  if (progress.phase === "error") {
    return `<div class="updater-progress is-error" data-update-progress data-phase="error">
      <div class="updater-progress-head">
        <span>${escapeHtml(t("updater.downloadError", { error: String(progress.error ?? "unknown") }))}</span>
      </div>
    </div>`;
  }
  return "";
}

function updaterCardMarkup(status: UpdateStatus): string {
  const current = String(status.current_version || `v${state.version}`);
  const label = statusLabel(status.status);
  const canApply = status.status === "update_available" && status.update_available;
  const progress = state.updateProgress;
  const downloading = progress?.phase === "downloading";
  const ready = progress?.phase === "ready_to_restart" || state.updateReady;
  const notesText = releaseNotesMarkdown(status);
  const notes = markdown(notesText);
  const hasNotes = Boolean(String(status.notes ?? status.notes_summary ?? "").trim());
  const releaseUrl = status.release_url ? String(status.release_url) : "";
  const channel = state.updateChannel === "preview" || state.updateChannel === "rc" ? "rc" : "stable";
  const percent = Math.max(0, Math.min(100, Math.round(Number(progress?.percent ?? 0))));
  const applyLabel = downloading
    ? t("updater.pillDownloading", { percent })
    : t("updater.downloadVerify");
  const applyDisabled = !canApply || downloading || ready;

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
    <div class="updater-preferences">
      <label class="updater-pref-field">
        <span>${escapeHtml(t("updater.channel"))}</span>
        <select data-update-channel aria-label="${escapeHtml(t("updater.channel"))}">
          <option value="stable"${channel === "stable" ? " selected" : ""}>${escapeHtml(t("updater.channelStable"))}</option>
          <option value="rc"${channel === "rc" ? " selected" : ""}>${escapeHtml(t("updater.channelRc"))}</option>
        </select>
        <small>${escapeHtml(t("updater.channelDesc"))}</small>
      </label>
      <label class="updater-pref-toggle">
        <input type="checkbox" data-update-auto-download${state.updateAutoDownload ? " checked" : ""}>
        <span>
          <strong>${escapeHtml(t("updater.autoDownload"))}</strong>
          <small>${escapeHtml(t("updater.autoDownloadDesc"))}</small>
        </span>
      </label>
    </div>
    ${updaterProgressMarkup()}
    <p class="updater-notes-label">${escapeHtml(t("updater.notesTitle"))}</p>
    <div class="updater-notes markdown-body" data-updater-notes tabindex="0" role="region" aria-label="${escapeHtml(t("updater.notesTitle"))}">${notes}</div>
    ${(hasNotes || releaseUrl) ? `<button type="button" class="link-button updater-release" data-update-notes ${MIN}>${escapeHtml(t("updater.viewNotes"))}</button>` : ""}
    <div class="updater-actions">
      <button type="button" class="ghost-button small" data-update-check>${escapeHtml(t("updater.checkNow"))}</button>
      ${ready ? `<button type="button" class="primary-button small" data-update-restart>${escapeHtml(t("updater.restartNow"))}</button>` : ""}
      <button type="button" class="primary-button small" data-update-apply${applyDisabled ? " disabled" : ""}>${escapeHtml(applyLabel)}</button>
    </div>
  </div>`;
}

const MIN = "";

function bindCard(card: HTMLElement, onCheck: UpdateCallback, onApply: UpdateCallback): void {
  card.querySelector<HTMLElement>("[data-update-check]")?.addEventListener("click", () => {
    void onCheck();
  });
  card.querySelector<HTMLElement>("[data-update-apply]")?.addEventListener("click", () => {
    void onApply();
  });
  card.querySelector<HTMLElement>("[data-update-notes]")?.addEventListener("click", () => {
    openReleaseNotesModal(currentStatus());
  });
  const restart = card.querySelector<HTMLElement>("[data-update-restart]");
  if (restart) {
    restart.addEventListener("click", () => {
      void restartToUpdate();
    });
  }
  const channel = card.querySelector<HTMLSelectElement>("[data-update-channel]");
  channel?.addEventListener("change", () => {
    const raw = channel.value;
    const value = raw === "preview" || raw === "rc" ? raw : "stable";
    state.updateChannel = value;
    void patchSettings({ update_channel: value }).then(() => onCheck());
  });
  const auto = card.querySelector<HTMLInputElement>("[data-update-auto-download]");
  auto?.addEventListener("change", () => {
    state.updateAutoDownload = auto.checked;
    void patchSettings({ update_auto_download_enabled: auto.checked }).then(() => onCheck());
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
    target.querySelector<HTMLElement>("[data-update-notes]")?.addEventListener("click", () => {
      openReleaseNotesModal(currentStatus());
    });
    target.querySelector<HTMLElement>("[data-update-restart]")?.addEventListener("click", () => {
      void restartToUpdate();
    });
    const channel = target.querySelector<HTMLSelectElement>("[data-update-channel]");
    channel?.addEventListener("change", () => {
      const raw = channel.value;
      const value = raw === "preview" || raw === "rc" ? raw : "stable";
      state.updateChannel = value;
      void patchSettings({ update_channel: value }).then(async () => {
        await fetchUpdateStatus(true);
        refresh();
      });
    });
    const auto = target.querySelector<HTMLInputElement>("[data-update-auto-download]");
    auto?.addEventListener("change", () => {
      state.updateAutoDownload = auto.checked;
      void patchSettings({ update_auto_download_enabled: auto.checked }).then(async () => {
        await fetchUpdateStatus(true);
        refresh();
      });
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
