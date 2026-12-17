// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Application shell view controller.
//!
//! Owns the `#main-views` host inside `<main>` and toggles the active
//! `<section data-shell-view="...">` while guaranteeing that `#sidebar`
//! remains visible and unobstructed after every view switch.

export type ShellView =
  | "chat"
  | "automations"
  | "mcp"
  | "plugins"
  | "models"
  | "memory"
  | "settings";

export const SHELL_VIEWS: readonly ShellView[] = [
  "chat",
  "automations",
  "mcp",
  "plugins",
  "models",
  "memory",
  "settings",
];

export interface AppShellOptions {
  root?: Document | HTMLElement;
  initialView?: ShellView;
  createMissingSections?: boolean;
  onChange?: (view: ShellView) => void;
}

export function isShellView(value: string): value is ShellView {
  return (SHELL_VIEWS as readonly string[]).includes(value);
}

/**
 * Keep the left navigation visible and interactive. Recover from any
 * accidental hidden/aria-hidden/inert/display-none state left behind by a
 * page-level overlay.
 */
export function ensureSidebarVisible(root?: ParentNode): HTMLElement | null {
  const scope = root ?? (typeof document !== "undefined" ? document : undefined);
  if (!scope) return null;

  const candidate =
    (scope as unknown as Element).matches?.("#sidebar") === true
      ? (scope as unknown as HTMLElement)
      : scope.querySelector<HTMLElement>("#sidebar");
  const sidebar = candidate;
  if (!sidebar) return null;

  if (sidebar.hidden) sidebar.hidden = false;
  sidebar.removeAttribute("aria-hidden");
  sidebar.removeAttribute("inert");
  if (sidebar.style.display === "none") sidebar.style.display = "";
  if (sidebar.style.visibility === "hidden") sidebar.style.visibility = "";
  if (sidebar.style.pointerEvents === "none") sidebar.style.pointerEvents = "";
  return sidebar;
}

export class AppShellController {
  private readonly root: Document | HTMLElement;
  private readonly createMissingSections: boolean;
  private readonly onChange?: (view: ShellView) => void;
  private readonly mainEl: HTMLElement;
  private readonly viewsEl: HTMLElement;
  private currentView: ShellView;

  constructor(rootOrOptions?: AppShellOptions | Document | HTMLElement) {
    let options: AppShellOptions = {};
    if (
      rootOrOptions &&
      typeof (rootOrOptions as { querySelector?: unknown }).querySelector === "function"
    ) {
      this.root = rootOrOptions as Document | HTMLElement;
    } else {
      options = (rootOrOptions as AppShellOptions | undefined) ?? {};
      const fallbackRoot = typeof document !== "undefined" ? document : undefined;
      if (!options.root && !fallbackRoot) {
        throw new Error("AppShellController requires a document or root element");
      }
      this.root = options.root ?? (fallbackRoot as Document);
    }

    this.createMissingSections = options.createMissingSections !== false;
    this.onChange = options.onChange;
    this.currentView = options.initialView ?? "chat";
    this.mainEl = this.resolveMain();
    this.viewsEl = this.ensureMainViews();
    ensureSidebarVisible(this.root);
    this.show(this.currentView);
  }

  get main(): HTMLElement {
    return this.mainEl;
  }

  get views(): HTMLElement {
    return this.viewsEl;
  }

  get sidebar(): HTMLElement | null {
    return ensureSidebarVisible(this.root);
  }

  get activeView(): ShellView {
    return this.currentView;
  }

  get view(): ShellView {
    return this.currentView;
  }

  mount(): this {
    ensureSidebarVisible(this.root);
    this.show(this.currentView);
    return this;
  }

  show(view: ShellView): void {
    if (!isShellView(view)) return;
    this.currentView = view;

    ensureSidebarVisible(this.root);

    let target = this.findSection(view);
    if (!target && this.createMissingSections) {
      target = this.createSection(view);
    }

    const sections = Array.from(
      this.mainEl.querySelectorAll<HTMLElement>("section[data-shell-view]"),
    );
    if (target && !sections.includes(target)) sections.push(target);

    for (const section of sections) {
      const active = section === target;
      section.hidden = !active;
      if (active) {
        section.removeAttribute("aria-hidden");
        section.setAttribute("data-active", "true");
      } else {
        section.setAttribute("aria-hidden", "true");
        section.removeAttribute("data-active");
      }
    }

    this.onChange?.(view);
  }

  setView(view: ShellView): void {
    this.show(view);
  }

  destroy(): void {
    // No persistent listeners are attached; keep the DOM in its current state.
  }

  private resolveMain(): HTMLElement {
    const root = this.root;
    const rootElement =
      (root as unknown as Element).nodeType === 1
        ? (root as unknown as HTMLElement)
        : null;

    if (rootElement && rootElement.tagName.toLowerCase() === "main") {
      return rootElement;
    }

    const main = root.querySelector<HTMLElement>("main");
    if (main) return main;

    const doc =
      (root as unknown as Node).nodeType === 9
        ? (root as unknown as Document)
        : (rootElement?.ownerDocument ?? (typeof document !== "undefined" ? document : undefined));
    if (!doc) throw new Error("AppShellController requires a document");

    const created = doc.createElement("main");
    created.className = "main";
    (doc.body ?? (root as unknown as HTMLElement)).appendChild(created);
    return created;
  }

  private ensureMainViews(): HTMLElement {
    const existing = this.mainEl.querySelector<HTMLElement>("#main-views");
    if (existing) {
      if (existing.hidden) existing.hidden = false;
      existing.removeAttribute("aria-hidden");
      return existing;
    }

    const doc = this.mainEl.ownerDocument;
    const host = doc.createElement("div");
    host.id = "main-views";
    host.className = "main-views";
    host.setAttribute("data-main-views", "");
    this.mainEl.appendChild(host);
    return host;
  }

  private findSection(view: ShellView): HTMLElement | null {
    const sections = this.mainEl.querySelectorAll<HTMLElement>("section[data-shell-view]");
    for (const section of Array.from(sections)) {
      if (section.getAttribute("data-shell-view") === view) return section;
    }
    return null;
  }

  private createSection(view: ShellView): HTMLElement {
    const doc = this.viewsEl.ownerDocument;
    const section = doc.createElement("section");
    section.setAttribute("data-shell-view", view);
    section.className = `shell-view shell-view-${view}`;
    this.viewsEl.appendChild(section);
    return section;
  }
}
