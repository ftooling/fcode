// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared action infrastructure: UI render hooks, DOM helpers, timeline notes
//! and window-title sync used across the modularised action modules.

import { isTauri } from "../api/client";
import { cleanSessionTitle, workspaceName } from "../lib/format";
import type { ShellView } from "../ui/app-shell";
import { state } from "./store";

export interface UiRenderHooks {
  renderChat: () => void;
  renderSidePanel: () => void;
  renderInspector: () => void;
  renderWorkspaceTabs: () => void;
  applyTheme: () => void;
  applyLocaleToChrome: () => void;
  toast: (message: string) => void;
  openProviderWizard: (id?: string) => void;
  openSettingsHub: () => void;
  openAutomationsStudio: () => void;
  showHelp: () => void;
  showManualPath: () => void;
  showSwarmModal: () => void;
  closeModal: () => void;
  openRenameSession?: () => void;
  /** Switch the central AppShell view from state actions (session/project open). */
  showShellView?: (view: ShellView) => void;
  /** Re-render the top-right update pill after update status changes. */
  renderUpdatePill?: () => void;
  /** Open or close the inspector with shared focus/scrim/aria management. */
  setInspector?: (open: boolean) => void;
  /** Invalidate daemon-scoped caches after an offline transition or reconnect. */
  onDaemonConnectionChanged?: (online: boolean) => void;
}

/** Live binding: reassigned once by `registerActionHooks` during boot. */
export let hooks: UiRenderHooks;

export function registerActionHooks(nextHooks: UiRenderHooks): void {
  hooks = nextHooks;
}

export function el<T extends HTMLElement = HTMLElement>(selector: string): T | null {
  return document.querySelector<T>(selector);
}

/** Append a quiet, concise system note to the chat timeline. */
export function pushSystemNote(text: string): void {
  state.messages.push({ role: "system", text, tools: [] });
}

/**
 * Compose the window title cleanly:
 * - draft / no workspace and no session → `fcode`
 * - workspace open, draft/untitled session → `<workspace> · fcode`
 * - active titled session in workspace → `<title> · <workspace> · fcode`
 *
 * `"new session"` / `"yeni oturum"`, empty titles, legacy `desktop · `
 * prefixes and raw session UUIDs count as untitled. Explicit titles equal to
 * the workspace name are preserved (ADR 0012).
 */
export function computeWindowTitle(): string {
  const cleanTitle = cleanSessionTitle(state.title);
  const workspace = state.cwd ? workspaceName(state.cwd).trim() : "";
  const workspaceIsBrand = workspace.toLowerCase() === "fcode";
  if (!cleanTitle) {
    if (!workspace || workspaceIsBrand) return "fcode";
    return `${workspace} · fcode`;
  }
  if (workspace && cleanTitle.toLowerCase() === workspace.toLowerCase()) {
    if (workspaceIsBrand) return "fcode";
    return `${cleanTitle} · fcode`;
  }
  if (workspaceIsBrand) return `${cleanTitle} · fcode`;
  if (workspace) return `${cleanTitle} · ${workspace} · fcode`;
  return `${cleanTitle} · fcode`;
}

/** Mirror the current session/workspace context into the OS window title. */
export function syncWindowTitle(): void {
  const nextTitle = computeWindowTitle();
  document.title = nextTitle;
  if (isTauri()) {
    void import("../bindings")
      .then((b) => b.commands.setWindowTitle(nextTitle))
      .catch(() => {});
  }
}
