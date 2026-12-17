// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared modal layer for body-level dialogs (onboarding, updater, importer)
//! and the nested dialog layer.
//!
//! The onboarding/updater/importer overlays used to be plain `aria-modal`
//! divs that nothing managed: Tab walked straight through them, Escape did
//! nothing, and background content stayed interactive. They now run through
//! the repo's `ModalStack`, which provides the focus trap, Escape dismissal,
//! backdrop dismissal, layer z-indexing and focus restoration. While any
//! `.onboarding-modal` layer is open the application background is additionally
//! marked `inert` + `aria-hidden` so assistive tech and pointer input cannot
//! reach it.

import { ModalStack, type ModalLayer, type ModalLayerOptions } from "./modal";

/** Singleton stack shared by the managed body-level dialogs. */
export const overlayStack = new ModalStack();

let chromeLayersOpen = 0;

function setBackgroundInert(active: boolean): void {
  const app = document.getElementById("app");
  if (!app) return;
  if (active) {
    app.setAttribute("inert", "");
    app.setAttribute("aria-hidden", "true");
  } else {
    app.removeAttribute("inert");
    app.removeAttribute("aria-hidden");
  }
}

export interface ManagedOverlayOptions {
  /** Explicit dialog element inside the overlay (defaults to the stack query). */
  dialog?: HTMLElement | null;
  /** Element to focus once the overlay opens. */
  initialFocus?: HTMLElement | null;
  /** Extra teardown invoked after the overlay node is removed. */
  onClose?: () => void;
}

/**
 * Mount a body-level overlay as a managed dialog layer: focus trap, Escape,
 * backdrop dismissal, focus restoration, and background inert/aria-hidden
 * for `.onboarding-modal` surfaces. Closing removes the node from the DOM.
 */
export function pushManagedOverlay(
  overlay: HTMLElement,
  options: ManagedOverlayOptions = {},
): ModalLayer {
  const isChrome = overlay.classList.contains("onboarding-modal");
  const callerOnClose = options.onClose;
  const layerOptions: ModalLayerOptions = {
    element: overlay,
    dialog: options.dialog ?? null,
    initialFocus: options.initialFocus ?? null,
    onClose: () => {
      if (isChrome) {
        chromeLayersOpen = Math.max(0, chromeLayersOpen - 1);
        if (chromeLayersOpen === 0) setBackgroundInert(false);
      }
      if (overlay.isConnected) overlay.remove();
      callerOnClose?.();
    },
  };
  const layer = overlayStack.push(layerOptions);
  if (isChrome) {
    chromeLayersOpen += 1;
    setBackgroundInert(true);
  }
  return layer;
}

/**
 * Register a persistent overlay layer (e.g. `#modal-nested`) with the stack
 * when it becomes visible. If a managed `.onboarding-modal` layer is already
 * open, the new layer takes over Escape/Tab handling so focus can never walk
 * back into the dialog underneath it.
 */
export function ensureManagedLayer(
  element: HTMLElement,
  dialog: HTMLElement,
  returnFocus?: HTMLElement | null,
): ModalLayer | null {
  if (overlayStack.isTop(element)) return overlayStack.top();
  const alreadyManaged = element.dataset.managedLayer === "1";
  element.dataset.managedLayer = "1";
  if (alreadyManaged) {
    // Re-show of an already registered layer: it must become the top layer.
    overlayStack.close(element);
    return overlayStack.push({ element, dialog, returnFocus: returnFocus ?? null });
  }
  return overlayStack.push({ element, dialog, returnFocus: returnFocus ?? null });
}

/** Close a managed layer by element; returns false when it was not open. */
export function closeManagedLayer(element: HTMLElement): boolean {
  return overlayStack.close(element);
}
