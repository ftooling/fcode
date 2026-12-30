// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Modal overlay manager, focus restoration, and workspace/swarm/help dialogs.

import { cloneRepoDesktop, createWorktreeDesktop, isTauri } from "../api/client";
import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import { closeManagedLayer, ensureManagedLayer } from "../ui/overlay";
import { state } from "../state/store";

let modalReturnFocus: HTMLElement | null = null;

function getNestedModal(): HTMLElement {
  let el = document.querySelector<HTMLElement>("#modal-nested");
  if (!el) {
    el = document.createElement("div");
    el.id = "modal-nested";
    el.className = "modal modal-nested";
    el.hidden = true;
    el.innerHTML = `<div class="modal-card" id="modal-nested-card" role="dialog" aria-modal="true" aria-label="${escapeHtml(t("modal.ariaLabel"))}"></div>`;
    document.body.appendChild(el);
    el.addEventListener("click", (event) => { if (event.target === el) closeNestedModal(); });
  }
  return el;
}

export function ensureNestedModal(): HTMLElement {
  return getNestedModal();
}

function $<T extends HTMLElement = HTMLElement>(selector: string): T {
  const el = document.querySelector<T>(selector);
  if (!el) throw new Error(`missing element ${selector}`);
  return el;
}

export function visibleFocusable(container: HTMLElement): HTMLElement[] {
  return [
    ...container.querySelectorAll<HTMLElement>(
      "button, [href], input, textarea, select, [tabindex]:not([tabindex='-1'])",
    ),
  ].filter((element) => !element.hasAttribute("disabled") && element.getClientRects().length > 0);
}

export function trapFocus(container: HTMLElement, event: KeyboardEvent): void {
  const focusable = visibleFocusable(container);
  if (focusable.length === 0) return;
  const first = focusable[0];
  const last = focusable[focusable.length - 1];
  const active = document.activeElement as HTMLElement | null;
  if (!active || !container.contains(active)) {
    event.preventDefault();
    (event.shiftKey ? last : first).focus();
    return;
  }
  if (event.shiftKey && active === first) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && active === last) {
    event.preventDefault();
    first.focus();
  }
}

/** Markers identifying the dialog content of the long-lived hub dialogs. */
export const SETTINGS_HUB_MARKER = "[data-settings-hub-modal]";
export const AUTOMATIONS_STUDIO_MARKER = ".automation-studio-modal";

function wireModalCloseButtons(card: HTMLElement, onClose: () => void): void {
  card.querySelectorAll<HTMLElement>("[data-close-modal]").forEach((button) => {
    button.addEventListener("click", onClose);
  });
}

/** Swap the card content, re-wire close buttons, and optionally refocus. */
function renderModalCard(
  card: HTMLElement,
  html: string,
  wide: boolean,
  onClose: () => void,
  autoFocus: boolean,
): void {
  card.classList.toggle("modal-card-wide", wide);
  card.innerHTML = html;
  wireModalCloseButtons(card, onClose);
  if (autoFocus) {
    const candidates = [
      ...card.querySelectorAll<HTMLElement>(
        "[data-provider-catalog-search], [data-wizard-connect-key], [data-wizard-connect], input:not([disabled]), textarea, select, [data-wizard-preset], [data-settings], button:not([data-close-modal])",
      ),
    ].filter((element) => element.getClientRects().length > 0 && !element.closest("details:not([open])"));
    const preferred = candidates.find((element) =>
      element.matches("[data-provider-catalog-search], [data-wizard-connect-key], input, textarea, select, [data-wizard-connect], [data-settings], [data-wizard-preset]"),
    ) ?? candidates.find((element) => element.matches("button:not([data-close-modal])"));
    preferred?.focus();
  }
}

export function showModal(html: string, wide = false): void {
  const baseModal = $("#modal");
  // If the base modal is already visible (e.g. Settings hub open) or an onboarding
  // dialog is present and we need to stack, open into the nested layer so the
  // underlying dialog remains intact (Onboarding Step 2 -> Provider Connect).
  const onboardingOpen = !!document.querySelector<HTMLElement>(".onboarding-modal");
  if (!baseModal.hidden || onboardingOpen) {
    const trigger = document.activeElement as HTMLElement | null;
    const nested = getNestedModal();
    const card = nested.querySelector<HTMLElement>("#modal-nested-card")!;
    nested.hidden = false;
    renderModalCard(card, html, wide, closeNestedModal, true);
    ensureManagedLayer(nested, card, trigger);
    return;
  }
  modalReturnFocus = document.activeElement as HTMLElement | null;
  baseModal.hidden = false;
  renderModalCard($("#modal-card"), html, wide, closeModal, true);
}

/**
 * Re-render the currently open dialog **in place** instead of stacking a
 * duplicate copy on top of it. Data refreshes while a dialog is open used to
 * route through `showModal`, which re-rendered the whole hub into
 * `#modal-nested` and left a stale base dialog underneath (Esc closed only
 * the copy). Same-dialog navigation and data refreshes use this instead;
 * genuinely new dialogs keep using `showModal`/`ensureNestedModal`.
 */
function stableFocusSelector(node: Element | null): string | null {
  if (!(node instanceof HTMLElement)) return null;
  for (const attr of ["data-setting", "data-settings", "data-action", "data-tab", "data-set-locale", "data-wizard-preset", "data-wizard-back", "data-wizard-connect", "data-wizard-custom"]) {
    const value = node.getAttribute(attr);
    if (value) {
      const escaped = value.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
      return `[${attr}="${escaped}"]`;
    }
  }
  if (node.id) return `#${node.id.replace(/[^A-Za-z0-9_-]/g, "\\$&")}`;
  return null;
}

export function refreshModal(html: string, wide = false): boolean {
  const nested = document.querySelector<HTMLElement>("#modal-nested");
  const activeCard = nested && !nested.hidden
    ? nested.querySelector<HTMLElement>("#modal-nested-card")
    : null;
  if (activeCard) {
    const selector = activeCard.contains(document.activeElement)
      ? stableFocusSelector(document.activeElement)
      : null;
    renderModalCard(activeCard, html, wide, closeNestedModal, !selector);
    if (selector) activeCard.querySelector<HTMLElement>(selector)?.focus();
    return true;
  }
  const baseModal = document.querySelector<HTMLElement>("#modal");
  if (!baseModal || baseModal.hidden) return false;
  const card = document.querySelector<HTMLElement>("#modal-card");
  if (!card) return false;
  const selector = card.contains(document.activeElement)
    ? stableFocusSelector(document.activeElement)
    : null;
  renderModalCard(card, html, wide, closeModal, !selector);
  if (selector) card.querySelector<HTMLElement>(selector)?.focus();
  return true;
}

/** The card of whichever dialog layer is currently visible (nested wins). */
export function activeModalCard(): HTMLElement | null {
  const nested = document.querySelector<HTMLElement>("#modal-nested");
  if (nested && !nested.hidden) {
    return nested.querySelector<HTMLElement>("#modal-nested-card");
  }
  const baseModal = document.querySelector<HTMLElement>("#modal");
  if (baseModal && !baseModal.hidden) {
    return document.querySelector<HTMLElement>("#modal-card");
  }
  return null;
}

export function closeNestedModal(): void {
  const modal = document.querySelector<HTMLElement>("#modal-nested");
  if (!modal || modal.hidden) return;
  if (closeManagedLayer(modal)) {
    const card = document.querySelector<HTMLElement>("#modal-nested-card");
    if (card) card.classList.remove("modal-card-wide");
    return;
  }
  modal.hidden = true;
  const card = document.querySelector<HTMLElement>("#modal-nested-card");
  if (card) card.classList.remove("modal-card-wide");
}

/**
 * Shared confirmation dialog for destructive actions (remove MCP server,
 * delete plugin, delete provider key, remove routine). Routes through
 * `showModal`, so it correctly stacks on top of an open settings hub.
 */
export function showConfirmModal(options: {
  title: string;
  message: string;
  confirmLabel?: string;
  onConfirm: () => void | Promise<void>;
  onError?: (error: unknown) => void;
}): void {
  showModal(`<h2>${escapeHtml(options.title)}</h2>
    <p>${escapeHtml(options.message)}</p>
    <div class="modal-actions">
      <button type="button" class="ghost-button" data-close-modal="1">${escapeHtml(t("common.cancel"))}</button>
      <button type="button" class="primary-button danger" data-confirm-modal="1">${escapeHtml(options.confirmLabel ?? t("common.confirm"))}</button>
    </div>`);
  const card = activeModalCard();
  card?.querySelector<HTMLElement>("[data-confirm-modal]")?.addEventListener("click", () => {
    closeTopDialog();
    void Promise.resolve(options.onConfirm()).catch((error: unknown) => {
      if (options.onError) options.onError(error);
      else console.error(error);
    });
  });
}

/** Close whichever dialog layer is on top. */
export function closeTopDialog(): void {
  const nested = document.querySelector<HTMLElement>("#modal-nested");
  if (nested && !nested.hidden) closeNestedModal();
  else closeModal();
}

export function closeModal(): void {
  // If a nested modal is open, close it first (Escape / backdrop).
  const nested = document.querySelector<HTMLElement>("#modal-nested");
  if (nested && !nested.hidden) {
    closeNestedModal();
    return;
  }
  const modal = $("#modal");
  if (modal.hidden) return;
  modal.hidden = true;
  state.settingsHubOpen = false;
  state.automationsStudioOpen = false;
  $("#modal-card").classList.remove("modal-card-wide");
  modalReturnFocus?.focus();
  modalReturnFocus = null;
}

export function showHelpModal(): void {
  showModal(`
    <h2>${escapeHtml(t("modal.helpTitle"))}</h2>
    <p>${escapeHtml(t("welcome.heroSubtitle"))}</p>
    <div class="memory-item"><div class="content">
      <code>/help</code> · command guide<br/>
      <code>/plan</code> · <code>/ask</code> · <code>/auto</code> · <code>/swarm</code> · ${escapeHtml(t("modal.helpCmdPlan"))}<br/>
      <code>/automations</code> · ${escapeHtml(t("modal.helpCmdAutomations"))}<br/>
      <code>/providers</code> · ${escapeHtml(t("modal.helpCmdProviders"))}<br/>
      <code>/plugins</code> · ${escapeHtml(t("modal.helpCmdPlugins"))}<br/>
      <code>/usage</code> · ${escapeHtml(t("modal.helpCmdUsage"))}<br/>
      <code>/language en|tr|fa</code> · ${escapeHtml(t("modal.helpCmdLanguage"))}<br/>
      <code>/memory &lt;text&gt;</code> · ${escapeHtml(t("modal.helpCmdMemory"))}<br/>
      <code>/undo</code> · ${escapeHtml(t("modal.helpCmdUndo"))}
    </div></div>
    <div class="modal-actions"><button class="primary-button" data-close-modal="1">${escapeHtml(t("common.close"))}</button></div>
  `);
}

export function showRenameSessionModal(options: {
  initialTitle: string;
  onRename: (title: string) => Promise<boolean>;
}): void {
  showModal(`
    <h2>${escapeHtml(t("session.renameTitle"))}</h2>
    <form id="rename-session-form">
      <label for="rename-session-input">${escapeHtml(t("session.renameLabel"))}</label>
      <input id="rename-session-input" type="text" maxlength="100" autocomplete="off" value="${escapeHtml(options.initialTitle)}" placeholder="${escapeHtml(t("session.renamePlaceholder"))}" />
      <div id="rename-session-error" class="hint" style="color:var(--danger);min-height:1.2em"></div>
      <div class="modal-actions">
        <button class="ghost-button" type="button" data-close-modal="1">${escapeHtml(t("common.cancel"))}</button>
        <button class="primary-button" type="submit">${escapeHtml(t("session.renameSave"))}</button>
      </div>
    </form>`);
  const input = document.querySelector<HTMLInputElement>("#rename-session-input");
  if (input) {
    input.focus();
    input.select();
  }
  $("#rename-session-form")?.addEventListener("submit", async (event) => {
    event.preventDefault();
    const field = document.querySelector<HTMLInputElement>("#rename-session-input");
    const errorEl = document.querySelector<HTMLElement>("#rename-session-error");
    const value = field?.value.trim() ?? "";
    if (!value) {
      if (errorEl) errorEl.textContent = t("session.renameEmpty");
      field?.focus();
      return;
    }
    const submit = document.querySelector<HTMLButtonElement>("#rename-session-form button[type='submit']");
    if (submit) submit.disabled = true;
    try {
      const ok = await options.onRename(value);
      if (ok) closeTopDialog();
      else if (errorEl) errorEl.textContent = t("session.renameFailed");
    } finally {
      if (submit) submit.disabled = false;
    }
  });
}

export function showManualPathModal(onOpen: (path: string) => Promise<void>): void {
  showModal(`
    <h2>${escapeHtml(t("workspace.switcher.title"))}</h2>
    <p>${escapeHtml(t("modal.manualPathDesc"))}</p>
    <form id="manual-path-form">
      <label for="manual-path-input">${escapeHtml(t("modal.folderPath"))}</label>
      <input id="manual-path-input" value="${escapeHtml(state.cwd)}" />
      <div class="modal-actions">
        <button class="ghost-button" type="button" data-close-modal="1">${escapeHtml(t("common.cancel"))}</button>
        <button class="primary-button" type="submit">${escapeHtml(t("common.open"))}</button>
      </div>
    </form>`);
  $("#manual-path-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const path = ($("#manual-path-input") as HTMLInputElement).value.trim();
    if (!path) return;
    closeModal();
    void onOpen(path);
  });
}

export function showCloneRepoModal(
  onOpen: (path: string) => Promise<void>,
  onNotify: (msg: string) => void,
): void {
  showModal(`
    <h2>${escapeHtml(t("modal.cloneTitle"))}</h2>
    <p>${escapeHtml(t("modal.cloneDesc"))}</p>
    <form id="clone-repo-form">
      <label for="clone-url">${escapeHtml(t("modal.cloneUrl"))}</label>
      <input id="clone-url" placeholder="https://github.com/org/repo.git" />
      <label for="clone-dest">${escapeHtml(t("modal.cloneDest"))}</label>
      <input id="clone-dest" value="${escapeHtml(state.cwd ? `${state.cwd}/../repo` : "")}" />
      <div class="modal-actions">
        <button class="ghost-button" type="button" data-close-modal="1">${escapeHtml(t("common.cancel"))}</button>
        <button class="primary-button" type="submit">${escapeHtml(t("modal.cloneButton"))}</button>
      </div>
    </form>`);
  $("#clone-repo-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    const url = ($("#clone-url") as HTMLInputElement).value.trim();
    const dest = ($("#clone-dest") as HTMLInputElement).value.trim();
    if (!url || !dest) return;
    try {
      if (!isTauri()) throw new Error(t("modal.cloneDesktopOnly"));
      const cleaned = dest.replace(/[\\/]+$/, "");
      const index = Math.max(cleaned.lastIndexOf("/"), cleaned.lastIndexOf("\\"));
      const parent = index > 0 ? cleaned.slice(0, index) : state.cwd;
      const name = index >= 0 ? cleaned.slice(index + 1) : cleaned;
      const cloned = await cloneRepoDesktop(url, parent || state.cwd, name);
      closeModal();
      await onOpen(String(cloned || dest));
      onNotify(t("modal.cloned"));
    } catch (error) {
      onNotify(t("modal.cloneFailed", { error: String(error) }));
    }
  });
}

export function showNewWorktreeModal(
  onOpen: (path: string) => Promise<void>,
  onNotify: (msg: string) => void,
): void {
  showModal(`
    <h2>${escapeHtml(t("modal.worktreeTitle"))}</h2>
    <p>${escapeHtml(t("modal.worktreeDesc"))}</p>
    <form id="worktree-form">
      <label for="worktree-branch">${escapeHtml(t("modal.worktreeBranch"))}</label>
      <input id="worktree-branch" placeholder="feat/my-task" />
      <label for="worktree-path">${escapeHtml(t("modal.worktreePath"))}</label>
      <input id="worktree-path" value="${escapeHtml(state.cwd ? `${state.cwd}-wt` : "")}" />
      <div class="modal-actions">
        <button class="ghost-button" type="button" data-close-modal="1">${escapeHtml(t("common.cancel"))}</button>
        <button class="primary-button" type="submit">${escapeHtml(t("modal.worktreeButton"))}</button>
      </div>
    </form>`);
  $("#worktree-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    const branch = ($("#worktree-branch") as HTMLInputElement).value.trim();
    const path = ($("#worktree-path") as HTMLInputElement).value.trim();
    if (!branch || !path) return;
    try {
      if (!isTauri()) throw new Error(t("modal.worktreeDesktopOnly"));
      const created = await createWorktreeDesktop(state.cwd, branch, path);
      closeModal();
      await onOpen(String(created || path));
      onNotify(t("modal.worktreeReady", { branch }));
    } catch (error) {
      onNotify(t("modal.worktreeFailed", { error: String(error) }));
    }
  });
}

export function showSwarmModal(onStart: (goal: string) => Promise<void>): void {
  showModal(`
    <h2>${escapeHtml(t("swarm.start"))}</h2>
    <p>${escapeHtml(t("settings.swarmAutoDesc"))} (${escapeHtml(state.orchestratorMode)})</p>
    <form id="swarm-modal-form">
      <label for="swarm-goal-input">${escapeHtml(t("modal.missionGoal"))}</label>
      <textarea id="swarm-goal-input" rows="3" placeholder="${escapeHtml(t("modal.missionPlaceholder"))}"></textarea>
      <div class="modal-actions">
        <button class="ghost-button" type="button" data-close-modal="1">${escapeHtml(t("common.cancel"))}</button>
        <button class="primary-button" type="submit">${escapeHtml(t("swarm.start"))}</button>
      </div>
    </form>`);
  $("#swarm-modal-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const goal = ($("#swarm-goal-input") as HTMLTextAreaElement).value.trim();
    if (!goal) return;
    closeModal();
    void onStart(goal);
  });
}
