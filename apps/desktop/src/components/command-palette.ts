// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Keyboard-driven command palette overlay.

import { escapeHtml } from "../lib/format";
import { state } from "../state/store";

export interface PaletteAction {
  id: string;
  title: string;
  hint: string;
  run: () => void | Promise<void>;
}

let paletteReturnFocus: HTMLElement | null = null;
let actionsProvider: () => PaletteAction[] = () => [];

export function registerPaletteActions(provider: () => PaletteAction[]): void {
  actionsProvider = provider;
}

export function openCommandPalette(): void {
  const palette = document.querySelector<HTMLElement>("#command-palette");
  const input = document.querySelector<HTMLInputElement>("#command-input");
  if (!palette || !input) return;
  paletteReturnFocus = document.activeElement as HTMLElement | null;
  palette.hidden = false;
  state.commandSelection = 0;
  input.value = "";
  input.focus();
  renderCommandPalette();
}

export function closeCommandPalette(): void {
  const palette = document.querySelector<HTMLElement>("#command-palette");
  if (!palette || palette.hidden) return;
  palette.hidden = true;
  paletteReturnFocus?.focus();
  paletteReturnFocus = null;
}

function filteredActions(): PaletteAction[] {
  const query = (document.querySelector<HTMLInputElement>("#command-input")?.value ?? "")
    .trim()
    .toLowerCase();
  return actionsProvider().filter(
    (action) => !query || action.title.toLowerCase().includes(query) || action.hint.includes(query),
  );
}

export function renderCommandPalette(): void {
  const list = document.querySelector<HTMLElement>("#command-list");
  if (!list) return;
  const matches = filteredActions();
  if (state.commandSelection >= matches.length) {
    state.commandSelection = Math.max(0, matches.length - 1);
  }
  list.innerHTML =
    matches
      .map(
        (action, index) => `<button class="command-row ${index === state.commandSelection ? "active" : ""}" data-command-index="${index}">
          <span>${escapeHtml(action.title)}</span><small>${escapeHtml(action.hint)}</small>
        </button>`,
      )
      .join("") || `<div class="empty">No matching commands.</div>`;
}

export async function runPaletteSelection(): Promise<void> {
  const matches = filteredActions();
  const action = matches[state.commandSelection];
  closeCommandPalette();
  if (action) await action.run();
}
