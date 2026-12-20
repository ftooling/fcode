// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Viewport-aware floating surface positioning and lifecycle management.
//!
//! `computeFloatingGeometry` is a pure function so placement rules can be
//! verified without a DOM. `FloatingController` and `openFloatingSurface`
//! apply those rules to real elements using fixed positioning, mutual
//! exclusion, outside-click dismissal, Escape-to-close with focus return,
//! and resize/scroll repositioning.

export type Placement = "top-start" | "top-end" | "bottom-start" | "bottom-end";

export interface FloatingAnchorRect {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

export interface FloatingSurfaceSize {
  width: number;
  height: number;
}

export interface FloatingViewport {
  width: number;
  height: number;
}

export interface FloatingGeometryOptions {
  placement?: Placement;
  offset?: number;
  margin?: number;
}

export interface FloatingGeometry {
  left: number;
  top: number;
  maxHeight: number;
  maxWidth: number;
  placement: Placement;
}

const DEFAULT_PLACEMENT: Placement = "bottom-start";
const DEFAULT_OFFSET = 6;
const DEFAULT_MARGIN = 8;

function normalizePlacement(placement: Placement | undefined): Placement {
  if (
    placement === "top-start" ||
    placement === "top-end" ||
    placement === "bottom-start" ||
    placement === "bottom-end"
  ) {
    return placement;
  }
  return DEFAULT_PLACEMENT;
}

/**
 * Compute fixed-position geometry for a floating surface anchored to a rect.
 *
 * - Auto-flips vertically when the preferred side does not fit and the other
 *   side has more room.
 * - Shifts horizontally so the surface stays inside the viewport margin.
 * - Clamps vertically to the viewport margin.
 * - Caps `maxWidth` / `maxHeight` to the available space so internal
 *   scrolling handles constrained viewports.
 */
export function computeFloatingGeometry(
  anchorRect: FloatingAnchorRect,
  surfaceSize: FloatingSurfaceSize,
  viewport: FloatingViewport,
  opts: FloatingGeometryOptions = {},
): FloatingGeometry {
  const requested = normalizePlacement(opts.placement);
  const offset = Math.max(0, opts.offset ?? DEFAULT_OFFSET);
  const margin = Math.max(0, opts.margin ?? DEFAULT_MARGIN);

  const alignEnd = requested.endsWith("-end");
  const prefersTop = requested.startsWith("top");

  const viewportWidth = Math.max(0, viewport.width);
  const viewportHeight = Math.max(0, viewport.height);
  const surfaceWidth = Math.max(0, surfaceSize.width);
  const surfaceHeight = Math.max(0, surfaceSize.height);

  const spaceAbove = Math.max(0, anchorRect.top - offset - margin);
  const spaceBelow = Math.max(
    0,
    viewportHeight - margin - (anchorRect.bottom + offset),
  );

  let useTop = prefersTop;
  if (prefersTop) {
    if (surfaceHeight > spaceAbove && spaceBelow > spaceAbove) {
      useTop = false;
    }
  } else if (surfaceHeight > spaceBelow && spaceAbove > spaceBelow) {
    useTop = true;
  }

  const placement = `${useTop ? "top" : "bottom"}-${alignEnd ? "end" : "start"}` as Placement;

  const maxWidth = Math.max(0, viewportWidth - margin * 2);
  const maxHeight = Math.max(0, useTop ? spaceAbove : spaceBelow);

  const effectiveWidth = Math.min(surfaceWidth, maxWidth);
  const effectiveHeight = Math.min(surfaceHeight, maxHeight);

  let left = alignEnd ? anchorRect.right - effectiveWidth : anchorRect.left;
  const maxLeft = viewportWidth - margin - effectiveWidth;
  if (left > maxLeft) left = maxLeft;
  if (left < margin) left = margin;

  let top = useTop
    ? anchorRect.top - offset - effectiveHeight
    : anchorRect.bottom + offset;
  const maxTop = viewportHeight - margin - effectiveHeight;
  if (top > maxTop) top = maxTop;
  if (top < margin) top = margin;

  // Re-cap against the final top position so `top + maxHeight` can never
  // extend past the bottom margin, even when the top was clamped downward.
  const constrainedMaxHeight = Math.max(
    0,
    Math.min(maxHeight, viewportHeight - margin - top),
  );

  return {
    left,
    top,
    maxHeight: constrainedMaxHeight,
    maxWidth,
    placement,
  };
}

export interface FloatingSurfaceOptions {
  anchor: HTMLElement;
  surface: HTMLElement;
  placement?: Placement;
  offset?: number;
  margin?: number;
  /** Optional cap for scrollable surfaces such as pickers and mention lists. */
  maxHeight?: number;
  onClose?: () => void;
}

const activeControllers = new Set<FloatingController>();

/**
 * Registry mapping a surface element to its most recent controller so
 * toggle/Esc paths outside the controller can close it cleanly (no leaked
 * capture listeners, no stale `__floating` ad-hoc properties).
 */
const surfaceControllers = new WeakMap<HTMLElement, FloatingController>();

function ownerDocumentOf(element: HTMLElement): Document | undefined {
  return element.ownerDocument ?? (typeof document !== "undefined" ? document : undefined);
}

function readViewport(doc: Document): FloatingViewport {
  const win = doc.defaultView ?? (typeof window !== "undefined" ? window : undefined);
  const root = doc.documentElement;
  return {
    width: win?.innerWidth || root?.clientWidth || 0,
    height: win?.innerHeight || root?.clientHeight || 0,
  };
}

function focusElement(element: HTMLElement | null | undefined): void {
  if (!element || typeof element.focus !== "function") return;
  try {
    element.focus({ preventScroll: true });
  } catch {
    try {
      element.focus();
    } catch {
      // Focus is best-effort; never break dismissal on an unfocusable node.
    }
  }
}

export class FloatingController {
  readonly anchor: HTMLElement;
  readonly surface: HTMLElement;
  readonly placement: Placement;
  readonly offset: number;
  readonly margin: number;
  readonly maxHeight?: number;
  readonly onClose?: () => void;

  private opened = false;
  private doc?: Document;
  private win?: Window;
  private resizeObserver?: ResizeObserver;
  private rafId: number | null = null;

  constructor(options: FloatingSurfaceOptions) {
    this.anchor = options.anchor;
    this.surface = options.surface;
    this.placement = normalizePlacement(options.placement);
    this.offset = Math.max(0, options.offset ?? DEFAULT_OFFSET);
    this.margin = Math.max(0, options.margin ?? DEFAULT_MARGIN);
    this.maxHeight = options.maxHeight === undefined
      ? undefined
      : Math.max(0, options.maxHeight);
    this.onClose = options.onClose;
  }

  get isOpen(): boolean {
    return this.opened;
  }

  open(): this {
    if (this.opened) return this;
    closeAllFloatingSurfaces(this.surface);

    const doc = ownerDocumentOf(this.anchor) ?? ownerDocumentOf(this.surface);
    if (!doc) {
      this.opened = true;
      return this;
    }

    this.doc = doc;
    this.win = doc.defaultView ?? (typeof window !== "undefined" ? window : undefined);
    this.opened = true;

    this.surface.hidden = false;
    this.surface.removeAttribute("aria-hidden");
    // Measure the fully populated surface before revealing it so async or
    // first-click content can never be clipped off-screen.
    this.surface.style.visibility = "hidden";
    this.reposition();
    this.surface.style.visibility = "visible";
    this.observeContent();

    doc.addEventListener("keydown", this.handleKeyDown, true);
    doc.addEventListener("mousedown", this.handleOutsidePointer, true);
    doc.addEventListener("click", this.handleOutsidePointer, true);
    doc.addEventListener("scroll", this.handleViewportChange, true);
    this.win?.addEventListener("resize", this.handleViewportChange);
    this.win?.addEventListener("scroll", this.handleViewportChange, true);

    activeControllers.add(this);
    surfaceControllers.set(this.surface, this);
    return this;
  }

  close(restoreFocus = false): void {
    if (!this.opened) return;
    this.opened = false;

    if (this.doc) {
      this.doc.removeEventListener("keydown", this.handleKeyDown, true);
      this.doc.removeEventListener("mousedown", this.handleOutsidePointer, true);
      this.doc.removeEventListener("click", this.handleOutsidePointer, true);
      this.doc.removeEventListener("scroll", this.handleViewportChange, true);
    }
    if (this.win) {
      this.win.removeEventListener("resize", this.handleViewportChange);
      this.win.removeEventListener("scroll", this.handleViewportChange, true);
    }

    this.disconnectContentObserver();
    activeControllers.delete(this);
    this.surface.hidden = true;
    this.surface.style.visibility = "";

    if (restoreFocus) focusElement(this.anchor);
    this.onClose?.();
  }

  private observeContent(): void {
    this.disconnectContentObserver();
    if (typeof ResizeObserver !== "undefined") {
      this.resizeObserver = new ResizeObserver(() => this.scheduleReposition());
      this.resizeObserver.observe(this.surface);
      const first = this.surface.firstElementChild;
      if (first) this.resizeObserver.observe(first);
    }
    const win = this.win;
    if (win && typeof win.requestAnimationFrame === "function") {
      this.rafId = win.requestAnimationFrame(() => {
        this.rafId = null;
        if (this.opened) this.reposition();
      });
    }
  }

  private disconnectContentObserver(): void {
    this.resizeObserver?.disconnect();
    this.resizeObserver = undefined;
    if (this.rafId !== null && this.win) {
      try {
        this.win.cancelAnimationFrame(this.rafId);
      } catch {
        // Older engines may not expose cancelAnimationFrame.
      }
      this.rafId = null;
    }
  }

  private scheduleReposition(): void {
    if (!this.opened || this.rafId !== null) return;
    const win = this.win;
    if (!win || typeof win.requestAnimationFrame !== "function") {
      this.reposition();
      return;
    }
    this.rafId = win.requestAnimationFrame(() => {
      this.rafId = null;
      if (this.opened) this.reposition();
    });
  }

  reposition(): void {
    if (!this.opened) return;
    const doc = this.doc ?? ownerDocumentOf(this.anchor) ?? ownerDocumentOf(this.surface);
    if (!doc) return;

    const surface = this.surface;
    const style = surface.style;
    const viewport = readViewport(doc);
    const previousScrollTop = surface.scrollTop;

    // Measure in fixed viewport coordinates before final placement so CSS
    // ancestor padding/width constraints never skew the box size.
    style.position = "fixed";
    style.right = "auto";
    style.bottom = "auto";
    style.margin = "0";
    style.left = "0px";
    style.top = "0px";
    style.maxHeight = "none";
    style.maxWidth = `${Math.max(0, viewport.width - this.margin * 2)}px`;

    const rect = surface.getBoundingClientRect();
    const width = rect.width || surface.offsetWidth || 0;
    const rawHeight = rect.height || surface.offsetHeight || 0;
    const height = this.maxHeight === undefined ? rawHeight : Math.min(rawHeight, this.maxHeight);

    const geometry = computeFloatingGeometry(
      this.anchor.getBoundingClientRect(),
      { width, height },
      viewport,
      { placement: this.placement, offset: this.offset, margin: this.margin },
    );
    if (this.maxHeight !== undefined) {
      geometry.maxHeight = Math.min(geometry.maxHeight, this.maxHeight);
    }

    style.left = `${geometry.left}px`;
    style.top = `${geometry.top}px`;
    style.maxHeight = `${geometry.maxHeight}px`;
    style.maxWidth = `${geometry.maxWidth}px`;
    style.overflowY = "auto";
    style.zIndex = "var(--z-popover, 200)";
    surface.dataset.placement = geometry.placement;
    if (surface.scrollTop !== previousScrollTop) {
      surface.scrollTop = previousScrollTop;
    }
  }

  destroy(): void {
    this.close(false);
  }

  private handleKeyDown = (event: KeyboardEvent): void => {
    if (!this.opened || event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    this.close(true);
  };

  private handleOutsidePointer = (event: Event): void => {
    if (!this.opened) return;
    const target = event.target as Node | null;
    if (!target) return;
    if (this.surface.contains(target) || this.anchor.contains(target)) return;
    this.close(false);
  };

  private handleViewportChange = (event?: Event): void => {
    if (!this.opened) return;
    if (event?.type === "scroll") {
      const target = event.target as Node | null;
      if (target && (target === this.surface || this.surface.contains(target))) return;
    }
    this.reposition();
  };
}

export function openFloatingSurface(options: FloatingSurfaceOptions): FloatingController {
  return new FloatingController(options).open();
}

/** Return the live controller registered for a surface, if any. */
export function getFloatingController(surface: HTMLElement): FloatingController | undefined {
  return surfaceControllers.get(surface);
}

/**
 * Close a surface through its controller (removing capture-phase listeners)
 * and fall back to a plain `hidden` toggle when the surface was never opened
 * through `openFloatingSurface`.
 */
export function closeFloatingSurface(surface: HTMLElement, restoreFocus = false): void {
  const controller = surfaceControllers.get(surface);
  if (controller) controller.close(restoreFocus);
  surface.hidden = true;
}

export function closeAllFloatingSurfaces(except?: HTMLElement): void {
  for (const controller of [...activeControllers]) {
    if (except && controller.surface === except) continue;
    controller.close(false);
  }
}
