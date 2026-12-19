// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared action infrastructure: UI render hooks, DOM helpers, timeline notes
//! and window-title sync used across the modularised action modules.

import { isTauri } from "../api/client";
import { workspaceName } from "../lib/format";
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

/** Titles that mean "no real session title yet", in either supported locale. */
const UNTITLED_TITLES = new Set(["new session", "yeni oturum"]);

/**
 * Raw session UUIDs or truncated hex prefixes must never reach the title bar.
 * Segments allow 1-12 hex digits so full UUIDs (final 12-hex group) and any
 * truncated prefix are both rejected.
 */
const RAW_UUID_TITLE = /^[0-9a-f]{8}(?:-[0-9a-f]{1,12}){0,4}-?$/i;

/** Legacy `desktop · ` chrome prefix embedded in older daemon session titles. */
const LEGACY_TITLE_PREFIX = /^desktop\s*·\s*/i;

/** Reduce the stored session title to a clean human title, or "" if untitled. */
function cleanSessionTitle(): string {
  const title = (state.title ?? "").trim().replace(LEGACY_TITLE_PREFIX, "").trim();
  if (!title || RAW_UUID_TITLE.test(title)) return "";
  if (UNTITLED_TITLES.has(title.toLowerCase())) return "";
  return title;
}

/**
 * Compose the window title cleanly:
 * - draft / no workspace and no session → `fcode`
 * - workspace open, draft/untitled session → `<workspace> — fcode`
 * - active titled session in workspace → `<title> — <workspace> — fcode`
 *
 * `"new session"` / `"yeni oturum"`, empty titles, legacy `desktop · `
 * prefixes and raw session UUIDs count as untitled, and a title equal to the
 * workspace name (case-insensitive) is collapsed so the title bar never
 * repeats itself.
 */
export function computeWindowTitle(): string {
  const cleanTitle = cleanSessionTitle();
  const workspace = state.cwd ? workspaceName(state.cwd).trim() : "";
  const workspaceIsBrand = workspace.toLowerCase() === "fcode";
  if (!cleanTitle || cleanTitle.toLowerCase() === workspace.toLowerCase()) {
    if (!workspace || workspaceIsBrand) return "fcode";
    return `${workspace} — fcode`;
  }
  if (workspaceIsBrand) return `${cleanTitle} — fcode`;
  if (workspace) return `${cleanTitle} — ${workspace} — fcode`;
  return `${cleanTitle} — fcode`;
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
