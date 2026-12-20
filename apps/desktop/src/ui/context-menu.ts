// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Centralized native-feeling context menu primitive.
//!
//! Built on top of the shared floating-surface geometry (auto-flip, horizontal
//! shift, >= 8px viewport padding, zero clipping) with full keyboard support
//! (ArrowUp/ArrowDown/Home/End/Enter/Space/Escape), separators, destructive and
//! disabled items, icons, shortcut hints, outside-click/blur dismissal, and
//! focus restoration. Rendered fixed-position so no ancestor overflow clips it.

import { computeFloatingGeometry } from "./floating";

export interface ContextMenuItem {
  id: string;
  label: string;
  icon?: string;
  shortcut?: string;
  danger?: boolean;
  disabled?: boolean;
  separator?: boolean;
  onSelect?: () => void | Promise<void>;
}

export interface ContextMenuOptions {
  x: number;
  y: number;
  items: ContextMenuItem[];
  label?: string;
  anchor?: HTMLElement | null;
  returnFocus?: HTMLElement | null;
  onClose?: () => void;
}

const MENU_ID = "fcode-context-menu";
const VIEWPORT_MARGIN = 8;

interface ActiveMenuState {
  doc: Document;
  win: Window | null;
  surface: HTMLElement;
  anchor: HTMLElement | null;
  returnFocus: HTMLElement | null;
  items: ContextMenuItem[];
  onClose?: () => void;
}

let active: ActiveMenuState | null = null;
let clearClickSuppression: (() => void) | null = null;

function releaseClickSuppression(): void {
  clearClickSuppression?.();
  clearClickSuppression = null;
}

/** Swallow the click that follows an outside mousedown dismissal. */
function suppressNextClick(doc: Document): void {
  releaseClickSuppression();
  let timer: ReturnType<typeof setTimeout> | null = null;
  const cleanup = () => {
    doc.removeEventListener("click", suppressor, true);
    if (timer !== null) clearTimeout(timer);
    timer = null;
    clearClickSuppression = null;
  };
  const suppressor = (event: Event) => {
    event.preventDefault();
    event.stopPropagation();
    cleanup();
  };
  doc.addEventListener("click", suppressor, true);
  timer = setTimeout(cleanup, 400);
  clearClickSuppression = cleanup;
}

function escapeMarkup(value: string): string {
  return String(value)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function focusElement(element: HTMLElement | null | undefined): void {
  if (!element || typeof element.focus !== "function") return;
  try {
    element.focus({ preventScroll: true });
  } catch {
    try {
      element.focus();
    } catch {
      // Best-effort focus restoration only.
    }
  }
}

function ensureSurface(doc: Document): HTMLElement {
  let surface = doc.querySelector<HTMLElement>(`#${MENU_ID}`);
  if (!surface) {
    surface = doc.createElement("div");
    surface.id = MENU_ID;
    surface.className = "context-menu";
    surface.hidden = true;
    (doc.body ?? doc.documentElement).appendChild(surface);
  }
  return surface;
}

function enabledItems(surface: HTMLElement): HTMLButtonElement[] {
  return Array.from(
    surface.querySelectorAll<HTMLButtonElement>("[data-context-item]:not([disabled])"),
  );
}

function renderSurface(surface: HTMLElement, items: ContextMenuItem[], label: string): void {
  surface.setAttribute("role", "menu");
  surface.setAttribute("aria-label", label);
  surface.innerHTML = items
    .map((item) => {
      if (item.separator) {
        return `<div class="context-menu-separator" role="separator"></div>`;
      }
      const classes = [
        "context-menu-item",
        item.danger ? "danger" : "",
        item.disabled ? "disabled" : "",
      ]
        .filter(Boolean)
        .join(" ");
      const icon = item.icon
        ? `<span class="context-menu-icon" aria-hidden="true">${escapeMarkup(item.icon)}</span>`
        : `<span class="context-menu-icon" aria-hidden="true"></span>`;
      const shortcut = item.shortcut
        ? `<span class="context-menu-shortcut" aria-hidden="true">${escapeMarkup(item.shortcut)}</span>`
        : "";
      return `<button type="button" class="${classes}" role="menuitem" tabindex="-1" data-context-item="${escapeMarkup(item.id)}" ${item.disabled ? "disabled aria-disabled=\"true\"" : ""}><span class="context-menu-main">${icon}<span class="context-menu-label">${escapeMarkup(item.label)}</span></span>${shortcut}</button>`;
    })
    .join("");
}

function closeMenu(restoreFocus = false): void {
  const state = active;
  if (!state) return;
  active = null;
  releaseClickSuppression();
  const { doc, win, surface, anchor, returnFocus, onClose } = state;
  doc.removeEventListener("keydown", handleKeyDown, true);
  doc.removeEventListener("mousedown", handleOutsidePointer, true);
  doc.removeEventListener("click", handleOutsidePointer, true);
  doc.removeEventListener("contextmenu", handleOutsideContext, true);
  win?.removeEventListener("blur", handleWindowBlur);
  win?.removeEventListener("resize", handleViewportChange);
  win?.removeEventListener("scroll", handleViewportChange, true);
  surface.hidden = true;
  surface.innerHTML = "";
  const focusTarget = restoreFocus ? (returnFocus ?? anchor) : null;
  if (focusTarget) focusElement(focusTarget);
  onClose?.();
}

function handleKeyDown(event: KeyboardEvent): void {
  const state = active;
  if (!state) return;
  const { surface } = state;
  if (event.key === "Escape" || event.key === "Tab") {
    event.preventDefault();
    event.stopPropagation();
    closeMenu(true);
    return;
  }
  if (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Home" || event.key === "End") {
    event.preventDefault();
    event.stopPropagation();
    const items = enabledItems(surface);
    if (items.length === 0) return;
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    let nextIndex = 0;
    if (event.key === "ArrowDown") nextIndex = current < 0 ? 0 : (current + 1) % items.length;
    else if (event.key === "ArrowUp") nextIndex = current <= 0 ? items.length - 1 : current - 1;
    else if (event.key === "Home") nextIndex = 0;
    else nextIndex = items.length - 1;
    const next = items[nextIndex];
    next?.focus();
    try {
      next?.scrollIntoView?.({ block: "nearest" });
    } catch {
      // Scroll helpers are best-effort in headless environments.
    }
    return;
  }
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    event.stopPropagation();
    const focused = document.activeElement as HTMLButtonElement | null;
    if (focused && surface.contains(focused) && !focused.disabled) focused.click();
  }
}

function handleOutsidePointer(event: Event): void {
  const state = active;
  if (!state) return;
  const target = event.target as Node | null;
  if (!target) return;
  if (state.surface.contains(target) || state.anchor?.contains(target)) return;
  const doc = state.doc;
  const primaryMouseDown =
    event.type === "mousedown" &&
    ((event as MouseEvent).button === 0 || (event as MouseEvent).button === undefined);
  closeMenu(false);
  if (primaryMouseDown) suppressNextClick(doc);
}

function handleOutsideContext(event: Event): void {
  const state = active;
  if (!state) return;
  const target = event.target as Node | null;
  if (!target) return;
  if (state.surface.contains(target)) return;
  // A new context menu is about to open from the delegated handler; close the
  // previous one without swallowing the incoming event.
  closeMenu(false);
}

function handleWindowBlur(): void {
  closeMenu(false);
}

function handleViewportChange(event?: Event): void {
  const state = active;
  if (!state) return;
  if (event?.type === "scroll") {
    const target = event.target as Node | null;
    if (target && (target === state.surface || state.surface.contains(target))) return;
  }
  closeMenu(false);
}

function positionSurface(
  surface: HTMLElement,
  x: number,
  y: number,
  viewport: { width: number; height: number },
): void {
  const style = surface.style;
  style.position = "fixed";
  style.right = "auto";
  style.bottom = "auto";
  style.margin = "0";
  style.left = "0px";
  style.top = "0px";
  style.maxHeight = "none";
  style.maxWidth = `${Math.max(0, viewport.width - VIEWPORT_MARGIN * 2)}px`;
  style.visibility = "hidden";
  style.zIndex = "var(--z-context-menu, 450)";

  const rect = surface.getBoundingClientRect();
  const width = rect.width || surface.offsetWidth || 0;
  const height = rect.height || surface.offsetHeight || 0;
  const anchorRect = {
    left: x,
    top: y,
    right: x,
    bottom: y,
    width: 0,
    height: 0,
  };
  const geometry = computeFloatingGeometry(
    anchorRect,
    { width, height },
    viewport,
    { placement: "bottom-start", offset: 2, margin: VIEWPORT_MARGIN },
  );
  style.left = `${geometry.left}px`;
  style.top = `${geometry.top}px`;
  style.maxHeight = `${geometry.maxHeight}px`;
  style.maxWidth = `${geometry.maxWidth}px`;
  style.overflowY = "auto";
  style.visibility = "visible";
  surface.dataset.placement = geometry.placement;
}

function readViewport(doc: Document): { width: number; height: number } {
  const win = doc.defaultView ?? (typeof window !== "undefined" ? window : undefined);
  const root = doc.documentElement;
  return {
    width: win?.innerWidth || root?.clientWidth || 0,
    height: win?.innerHeight || root?.clientHeight || 0,
  };
}

/**
 * Open the singleton context menu at viewport coordinates `(x, y)`.
 * Replaces any already-open context menu first.
 */
export function openContextMenu(options: ContextMenuOptions): void {
  if (typeof document === "undefined") return;
  releaseClickSuppression();
  closeMenu(false);
  const items = options.items.filter((item) => item.separator || item.label);
  if (items.length === 0) return;

  const doc = document;
  const win = doc.defaultView ?? (typeof window !== "undefined" ? window : undefined);
  const surface = ensureSurface(doc);
  renderSurface(surface, items, options.label ?? "Menu");
  surface.hidden = false;
  surface.removeAttribute("aria-hidden");
  positionSurface(surface, options.x, options.y, readViewport(doc));

  active = {
    doc,
    win: win ?? null,
    surface,
    anchor: options.anchor ?? null,
    returnFocus: options.returnFocus ?? (doc.activeElement as HTMLElement | null),
    items,
    onClose: options.onClose,
  };

  doc.addEventListener("keydown", handleKeyDown, true);
  doc.addEventListener("mousedown", handleOutsidePointer, true);
  doc.addEventListener("click", handleOutsidePointer, true);
  doc.addEventListener("contextmenu", handleOutsideContext, true);
  win?.addEventListener("blur", handleWindowBlur);
  win?.addEventListener("resize", handleViewportChange);
  win?.addEventListener("scroll", handleViewportChange, true);

  surface.onclick = (event) => {
    const target = event.target as HTMLElement | null;
    const button = target?.closest<HTMLButtonElement>("[data-context-item]");
    if (!button || button.disabled) return;
    const id = button.dataset.contextItem ?? "";
    const item = items.find((candidate) => candidate.id === id && !candidate.separator);
    if (!item) return;
    event.preventDefault();
    event.stopPropagation();
    closeMenu(false);
    try {
      const result = item.onSelect?.();
      if (result && typeof (result as Promise<void>).catch === "function") {
        (result as Promise<void>).catch((error) => console.error("context menu action failed", error));
      }
    } catch (error) {
      console.error("context menu action failed", error);
    }
  };

  const first = enabledItems(surface)[0];
  if (first) focusElement(first);
  else focusElement(surface);
}

/** Recompute geometry while the menu is open (tests / virtual keyboard). */
export function repositionContextMenu(x: number, y: number): void {
  if (!active) return;
  positionSurface(active.surface, x, y, readViewport(active.doc));
}

export function closeContextMenu(restoreFocus = false): void {
  closeMenu(restoreFocus);
}

export function isContextMenuOpen(): boolean {
  return active !== null;
}
