// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Global WebView context-menu lockdown.
//!
//! Desktop shells must never expose the raw WebView2 browser menu (Reload,
//! Save As, Print, Inspect) on app chrome, sidebar rows, session lists, or
//! transcripts. This capture-phase listener suppresses the native menu
//! everywhere; the app's own localized `ContextMenu` primitive is opened by
//! the delegated bubble-phase handlers in `components/context-menus.ts`.

export function installWebViewContextMenuLockdown(
  root: Document = document,
): () => void {
  const handler = (event: Event): void => {
    // Always suppress the native browser/WebView2 menu. Editable fields,
    // selected text, projects, sessions, and messages get our own native-like
    // menu with Cut/Copy/Paste/Select all or app actions.
    event.preventDefault();
  };
  root.addEventListener("contextmenu", handler, true);
  return () => root.removeEventListener("contextmenu", handler, true);
}

/** Whether the event target is a native text-editing surface. */
export function isEditableTarget(target: EventTarget | null): boolean {
  const element = target as HTMLElement | null;
  if (!element || typeof element.closest !== "function") return false;
  const editable = element.closest<HTMLElement>(
    "input:not([type='checkbox']):not([type='radio']):not([type='button']):not([type='submit']):not([type='range']):not([type='color']), textarea, [contenteditable=''], [contenteditable='true']",
  );
  if (!editable) return false;
  if ((editable as HTMLInputElement).disabled) return false;
  if ((editable as HTMLInputElement).readOnly) return false;
  return true;
}
