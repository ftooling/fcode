// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Stacked modal dialog manager with focus trapping and focus restoration.
//!
//! Layer 0 renders at `--z-modal` (300). Nested layers render above it at
//! `--z-nested-modal` (400), so an onboarding dialog at layer 0 can open a
//! provider-connect dialog at layer 1 and return focus to the onboarding
//! trigger when layer 1 closes.

export interface ModalLayerOptions {
  element: HTMLElement;
  dialog?: HTMLElement | null;
  backdrop?: HTMLElement | null;
  dismissible?: boolean;
  initialFocus?: HTMLElement | null;
  returnFocus?: HTMLElement | null;
  restoreFocus?: boolean;
  onClose?: () => void;
}

export interface ModalLayer {
  readonly id: number;
  readonly element: HTMLElement;
  readonly dialog: HTMLElement;
  readonly backdrop: HTMLElement;
  readonly dismissible: boolean;
  close(): void;
}

interface LayerRecord extends ModalLayer {
  previousFocus: HTMLElement | null;
  returnFocus: HTMLElement | null;
  restoreFocus: boolean;
  onClose?: () => void;
  closed: boolean;
  clickTargets: HTMLElement[];
  backdropClickHandler: (event: MouseEvent) => void;
}

const FOCUSABLE_SELECTOR = [
  "a[href]",
  "area[href]",
  "button:not([disabled])",
  "input:not([disabled]):not([type='hidden'])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "summary",
  "iframe",
  "[contenteditable='true']",
  "[tabindex]:not([tabindex='-1'])",
].join(",");

export function getFocusableElements(container: HTMLElement): HTMLElement[] {
  return Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(
    (element) => {
      if (element.hasAttribute("disabled")) return false;
      if (element.getAttribute("aria-hidden") === "true") return false;
      if (element.getAttribute("tabindex") === "-1") return false;
      if (element.hidden) return false;
      if (element.closest("[hidden]") || element.closest("[inert]")) return false;
      if (element.style.display === "none" || element.style.visibility === "hidden") return false;
      return true;
    },
  );
}

function modalZIndexFor(index: number): string {
  if (index <= 0) return "var(--z-modal, 300)";
  if (index === 1) return "var(--z-nested-modal, 400)";
  return `calc(var(--z-modal, 300) + ${index * 100})`;
}

function focusWithFallback(element: HTMLElement | null | undefined): void {
  if (!element || typeof element.focus !== "function") return;
  try {
    element.focus({ preventScroll: true });
  } catch {
    try {
      element.focus();
    } catch {
      // Ignore unfocusable nodes.
    }
  }
}

export class ModalStack {
  private readonly providedDocument?: Document;
  private readonly layers: LayerRecord[] = [];
  private nextLayerId = 1;
  private keyListenerAttached = false;
  private readonly doc: Document | undefined;

  constructor(doc?: Document) {
    this.providedDocument = doc;
    this.doc = doc ?? (typeof document !== "undefined" ? document : undefined);
  }

  get size(): number {
    return this.layers.length;
  }

  get depth(): number {
    return this.layers.length;
  }

  top(): ModalLayer | null {
    return this.layers[this.layers.length - 1] ?? null;
  }

  push(input: ModalLayerOptions | HTMLElement): ModalLayer {
    const doc = this.resolveDocument();
    const options: ModalLayerOptions =
      input && typeof input === "object" && "element" in input
        ? (input as ModalLayerOptions)
        : { element: input as HTMLElement };
    const element = options.element;
    if (!element) throw new Error("ModalStack.push requires an element");

    const dialog =
      options.dialog ??
      element.querySelector<HTMLElement>(
        '[role="dialog"], [data-modal-dialog], .modal-card, .onboarding-card, .command-card',
      ) ??
      element;
    const backdrop = options.backdrop ?? element;
    const dismissible = options.dismissible !== false;
    const active = doc.activeElement as HTMLElement | null;
    const previousFocus = active && active !== doc.body ? active : null;

    const record: LayerRecord = {
      id: this.nextLayerId++,
      element,
      dialog,
      backdrop,
      dismissible,
      previousFocus,
      returnFocus: options.returnFocus ?? null,
      restoreFocus: options.restoreFocus !== false,
      onClose: options.onClose,
      closed: false,
      clickTargets: [],
      backdropClickHandler: () => {},
      close: () => {},
    };

    record.close = () => {
      this.close(record);
    };

    record.backdropClickHandler = (event: MouseEvent) => {
      if (record.closed || this.top()?.id !== record.id) return;
      if (!record.dismissible) return;
      const target = event.target as Node | null;
      if (!target) return;
      if (record.dialog.contains(target)) return;
      const targetElement = target as HTMLElement;
      const isBackdropTarget =
        target === record.backdrop ||
        target === record.element ||
        (typeof targetElement.hasAttribute === "function" &&
          targetElement.hasAttribute("data-modal-backdrop"));
      if (!isBackdropTarget) return;
      this.close(record);
    };

    element.hidden = false;
    element.removeAttribute("aria-hidden");
    if (!dialog.hasAttribute("aria-modal")) dialog.setAttribute("aria-modal", "true");
    if (!dialog.hasAttribute("role")) dialog.setAttribute("role", "dialog");
    element.setAttribute("data-modal-layer", String(this.layers.length));

    record.clickTargets =
      backdrop === element ? [element] : [element, backdrop];
    for (const target of record.clickTargets) {
      target.addEventListener("click", record.backdropClickHandler);
    }

    this.layers.push(record);
    this.reindexLayers();
    this.attachKeyListener(doc);
    this.focusLayer(record, options.initialFocus);

    return record;
  }

  open(input: ModalLayerOptions | HTMLElement): ModalLayer {
    return this.push(input);
  }

  closeTop(): boolean {
    const layer = this.top() as LayerRecord | null;
    if (!layer) return false;
    this.closeLayer(layer, true);
    return true;
  }

  pop(): boolean {
    return this.closeTop();
  }

  close(target?: ModalLayer | HTMLElement | number): boolean {
    if (target === undefined) return this.closeTop();

    let layer: LayerRecord | undefined;
    if (typeof target === "number") {
      layer = this.layers.find((candidate) => candidate.id === target);
    } else if (target && "element" in target) {
      layer = this.layers.find((candidate) => candidate.id === target.id);
    } else if (target) {
      const element = target as HTMLElement;
      layer =
        this.layers.find((candidate) => candidate.element === element) ??
        this.layers.find((candidate) => candidate.element.contains(element));
    }
    if (!layer) return false;
    this.closeLayer(layer, true);
    return true;
  }

  remove(target?: ModalLayer | HTMLElement | number): boolean {
    return this.close(target);
  }

  closeAll(): void {
    for (const layer of [...this.layers].reverse()) {
      if (!layer.closed) this.closeLayer(layer, true);
    }
  }

  clear(): void {
    this.closeAll();
  }

  isTop(element: HTMLElement): boolean {
    const top = this.top();
    return !!top && (top.element === element || top.element.contains(element));
  }

  destroy(): void {
    if (this.layers.length > 0) this.closeAll();
    this.detachKeyListener();
  }

  private resolveDocument(): Document {
    const doc = this.doc ?? this.providedDocument;
    if (!doc) throw new Error("ModalStack requires a document");
    return doc;
  }

  private reindexLayers(): void {
    this.layers.forEach((layer, index) => {
      layer.element.style.zIndex = modalZIndexFor(index);
      layer.element.setAttribute("data-modal-layer", String(index));
    });
  }

  private attachKeyListener(doc: Document): void {
    if (this.keyListenerAttached) return;
    doc.addEventListener("keydown", this.handleKeyDown, true);
    this.keyListenerAttached = true;
  }

  private detachKeyListener(): void {
    if (!this.keyListenerAttached) return;
    const doc = this.doc ?? this.providedDocument;
    doc?.removeEventListener("keydown", this.handleKeyDown, true);
    this.keyListenerAttached = false;
  }

  private focusLayer(layer: LayerRecord, preferred?: HTMLElement | null): void {
    if (preferred && typeof preferred.focus === "function") {
      focusWithFallback(preferred);
      return;
    }
    const focusable = getFocusableElements(layer.dialog);
    if (focusable.length > 0) {
      focusWithFallback(focusable[0]);
      return;
    }
    if (!layer.dialog.hasAttribute("tabindex")) {
      layer.dialog.setAttribute("tabindex", "-1");
    }
    focusWithFallback(layer.dialog);
  }

  private closeLayer(layer: LayerRecord, restoreFocus: boolean): void {
    if (layer.closed) return;
    const index = this.layers.indexOf(layer);
    if (index === -1) return;

    const wasTop = index === this.layers.length - 1;
    layer.closed = true;
    for (const target of layer.clickTargets) {
      target.removeEventListener("click", layer.backdropClickHandler);
    }
    layer.element.hidden = true;
    this.layers.splice(index, 1);
    this.reindexLayers();
    if (this.layers.length === 0) this.detachKeyListener();

    if (wasTop && restoreFocus && layer.restoreFocus) {
      const doc = this.resolveDocument();
      const target = layer.returnFocus ?? layer.previousFocus;
      if (
        target &&
        target.isConnected !== false &&
        typeof target.focus === "function"
      ) {
        focusWithFallback(target);
      }
      const newTop = this.top() as LayerRecord | null;
      const active = doc.activeElement as HTMLElement | null;
      if (
        newTop &&
        (!active ||
          active === doc.body ||
          !newTop.element.contains(active))
      ) {
        this.focusLayer(newTop);
      }
    }

    layer.onClose?.();
  }

  private handleKeyDown = (event: KeyboardEvent): void => {
    const layer = this.top() as LayerRecord | null;
    if (!layer) return;

    if (event.key === "Escape") {
      if (!layer.dismissible) return;
      event.preventDefault();
      event.stopPropagation();
      this.closeLayer(layer, true);
      return;
    }

    if (event.key !== "Tab") return;
    const container = layer.dialog;
    const focusable = getFocusableElements(container);
    event.preventDefault();

    if (focusable.length === 0) {
      if (!container.hasAttribute("tabindex")) container.setAttribute("tabindex", "-1");
      focusWithFallback(container);
      return;
    }

    const doc = this.resolveDocument();
    const active = doc.activeElement as HTMLElement | null;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    const activeIndex = active ? focusable.indexOf(active) : -1;

    if (activeIndex === -1) {
      focusWithFallback(event.shiftKey ? last : first);
      return;
    }

    if (event.shiftKey && activeIndex === 0) {
      focusWithFallback(last);
    } else if (!event.shiftKey && activeIndex === focusable.length - 1) {
      focusWithFallback(first);
    } else {
      focusWithFallback(focusable[activeIndex + (event.shiftKey ? -1 : 1)]);
    }
  };
}
