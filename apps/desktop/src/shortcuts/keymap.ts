// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Global & overlay keyboard shortcut manager preserving parity across TUI and Desktop.

import { closeCommandPalette, openCommandPalette } from "../components/command-palette";
import { closeModal, trapFocus } from "../components/modals";
import { closeFloatingSurface } from "../ui/floating";
import { state } from "../state/store";

export interface KeymapHandlers {
  newDraft: () => void;
  openNewWindow: () => void;
  toggleSidebar: () => void;
  toggleTerminal: () => void;
  cycleReasoning: () => void;
  openDiff: () => void;
  openSessions: () => void;
  clearTranscript: () => void;
  setInspector: (open: boolean) => void;
  stopTurn: () => Promise<void>;
  openSettingsHub: () => void;
}

/**
 * Pure modifier test for global shortcuts. On Turkish Q / International
 * (AltGr) keyboards the "`" key arrives as Ctrl+Alt+"," with
 * `getModifierState("AltGraph") === true`, which must never be mistaken
 * for a shortcut chord (typing "`" would open Settings). Returns `true`
 * only for a plain Ctrl/Cmd press without Alt or AltGraph held.
 */
export function isShortcutModifier(
  event: Pick<KeyboardEvent, "ctrlKey" | "metaKey" | "altKey"> & {
    getModifierState?: (key: string) => boolean;
  },
): boolean {
  const hasAltGraph =
    typeof event.getModifierState === "function" && event.getModifierState("AltGraph");
  return Boolean((event.ctrlKey || event.metaKey) && !event.altKey && !hasAltGraph);
}

export function bindGlobalKeymap(handlers: KeymapHandlers): void {
  document.addEventListener("keydown", (event) => {
    const modifier = isShortcutModifier(event);
    const key = event.key.toLowerCase();
    if (modifier && (key === "k" || key === "p")) {
      event.preventDefault();
      openCommandPalette();
      return;
    }
    if (modifier && key === ",") {
      event.preventDefault();
      handlers.openSettingsHub();
      return;
    }
    if (modifier && event.shiftKey && key === "n") {
      event.preventDefault();
      handlers.openNewWindow();
      return;
    }
    if (modifier && key === "n") {
      event.preventDefault();
      handlers.newDraft();
      return;
    }
    if (modifier && key === "b") {
      event.preventDefault();
      handlers.toggleSidebar();
      return;
    }
    if (modifier && (key === "`" || key === "/" || key === "~")) {
      event.preventDefault();
      handlers.toggleTerminal();
      return;
    }
    if (modifier && key === "r") {
      event.preventDefault();
      handlers.cycleReasoning();
      return;
    }
    if (modifier && key === "o") {
      event.preventDefault();
      handlers.openDiff();
      return;
    }
    if (modifier && key === "t") {
      event.preventDefault();
      handlers.openSessions();
      return;
    }
    if (modifier && key === "l") {
      event.preventDefault();
      handlers.clearTranscript();
      return;
    }

    const modal = document.querySelector<HTMLElement>("#modal");
    const palette = document.querySelector<HTMLElement>("#command-palette");
    const modelMenu = document.querySelector<HTMLElement>("#model-menu");
    const workspaceMenu = document.querySelector<HTMLElement>("#workspace-menu");
    const app = document.querySelector<HTMLElement>("#app");

    if (event.key === "Escape") {
      if (event.defaultPrevented) return;
      if (modal && !modal.hidden) {
        closeModal();
        event.preventDefault();
        return;
      }
      if (palette && !palette.hidden) {
        closeCommandPalette();
        event.preventDefault();
        return;
      }
      if (modelMenu && !modelMenu.hidden) {
        closeFloatingSurface(modelMenu, true);
        document.querySelector("#model-button")?.setAttribute("aria-expanded", "false");
        event.preventDefault();
        return;
      }
      if (workspaceMenu && !workspaceMenu.hidden) {
        closeFloatingSurface(workspaceMenu, true);
        document.querySelector("#workspace-menu-button")?.setAttribute("aria-expanded", "false");
        event.preventDefault();
        return;
      }
      if (app?.classList.contains("inspector-open")) {
        handlers.setInspector(false);
        event.preventDefault();
        return;
      }
      if (state.pending) {
        event.preventDefault();
        void handlers.stopTurn();
      }
      return;
    }

    if (event.key === "Tab" && modal && !modal.hidden) {
      const card = document.querySelector<HTMLElement>("#modal-card");
      if (card) trapFocus(card, event);
      return;
    }
    if (event.key === "Tab" && palette && !palette.hidden) {
      const card = document.querySelector<HTMLElement>(".command-card");
      if (card) trapFocus(card, event);
    }
  });
}
