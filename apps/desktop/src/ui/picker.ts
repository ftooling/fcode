// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Searchable list picker primitive shared by model, plugin, workspace and
//! other selection surfaces. Markup uses proper listbox/option roles and the
//! mounted controller filters live across label, subtitle and section.

export type PickerBadgeTone = "ready" | "dirty" | "clean" | "neutral";

export interface PickerItem {
  id: string;
  label: string;
  subtitle?: string;
  badge?: string;
  badgeTone?: PickerBadgeTone;
  section?: string;
  active?: boolean;
  meta?: Record<string, string>;
}

export interface SearchablePickerOptions {
  title: string;
  searchPlaceholder?: string;
  query?: string;
  emptyText?: string;
  items: PickerItem[];
  headerHtml?: string;
  footerHtml?: string;
  itemAttr?: string;
}

export interface MountSearchablePickerOptions extends SearchablePickerOptions {
  onSelect: (item: PickerItem, event: Event) => void;
  onEscape?: () => void;
}

let pickerRenderSequence = 0;

function escapeHtml(value: unknown): string {
  return String(value ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function normalizeItemAttr(itemAttr: string | undefined): string {
  if (!itemAttr) return "data-picker-item";
  return /^[a-zA-Z_:][-a-zA-Z0-9_:.]*$/.test(itemAttr) ? itemAttr : "data-picker-item";
}

export function filterPickerItems(items: PickerItem[], query: string | undefined): PickerItem[] {
  const needle = (query ?? "").trim().toLowerCase();
  if (!needle) return [...items];
  return items.filter((item) => {
    const fields = [item.label, item.subtitle ?? "", item.section ?? ""];
    return fields.some((field) => field.toLowerCase().includes(needle));
  });
}

function renderOption(
  item: PickerItem,
  index: number,
  activeIndex: number,
  listId: string,
  itemAttr: string,
): string {
  const selected = index === activeIndex;
  const tone: PickerBadgeTone =
    item.badgeTone === "ready" ||
    item.badgeTone === "dirty" ||
    item.badgeTone === "clean" ||
    item.badgeTone === "neutral"
      ? item.badgeTone
      : "neutral";

  const attrs = [
    `class="picker-item${selected ? " active" : ""}${item.active ? " is-current" : ""}"`,
    `role="option"`,
    `id="${escapeHtml(listId)}-option-${index}"`,
    `aria-selected="${selected ? "true" : "false"}"`,
    `data-picker-item="${escapeHtml(item.id)}"`,
    `data-picker-index="${index}"`,
  ];
  if (itemAttr !== "data-picker-item") {
    attrs.push(`${itemAttr}="${escapeHtml(item.id)}"`);
  }
  if (item.active) attrs.push(`data-active="true"`);

  const subtitle = item.subtitle
    ? `<span class="picker-item-subtitle">${escapeHtml(item.subtitle)}</span>`
    : "";
  const badge = item.badge
    ? `<span class="picker-badge picker-badge-${tone}" data-badge-tone="${tone}">${escapeHtml(item.badge)}</span>`
    : "";

  const metaEntries = item.meta ? Object.entries(item.meta) : [];
  const meta = metaEntries.length
    ? `<span class="picker-meta">${metaEntries
        .map(
          ([key, value]) =>
            `<span class="picker-meta-item" data-meta-key="${escapeHtml(key)}">${escapeHtml(value)}</span>`,
        )
        .join("")}</span>`
    : "";

  const side = badge || meta ? `<span class="picker-item-side">${badge}${meta}</span>` : "";

  return `<div ${attrs.join(" ")}>
    <span class="picker-item-body">
      <span class="picker-item-label">${escapeHtml(item.label)}</span>
      ${subtitle}
    </span>
    ${side}
  </div>`;
}

function renderPickerList(
  items: PickerItem[],
  activeIndex: number,
  emptyText: string,
  listId: string,
  itemAttr: string,
  title: string,
): string {
  const body = items.length
    ? (() => {
        let html = "";
        let openSection: string | null = null;
        items.forEach((item, index) => {
          const section = (item.section ?? "").trim();
          if (section !== openSection) {
            if (openSection !== null) html += `</div>`;
            openSection = section || null;
            if (section) {
              html += `<div class="picker-section" role="group" aria-label="${escapeHtml(section)}"><div class="picker-section-title">${escapeHtml(section)}</div>`;
            }
          }
          html += renderOption(item, index, activeIndex, listId, itemAttr);
        });
        if (openSection !== null) html += `</div>`;
        return html;
      })()
    : `<div class="picker-empty" role="status">${escapeHtml(emptyText)}</div>`;

  return `<div class="picker-list" id="${escapeHtml(listId)}" role="listbox" aria-label="${escapeHtml(title)}" data-picker-list>
    ${body}
  </div>`;
}

export function renderSearchablePickerMarkup(opts: SearchablePickerOptions): string {
  const listId = `picker-list-${++pickerRenderSequence}`;
  const placeholder = opts.searchPlaceholder ?? "Search…";
  const emptyText = opts.emptyText ?? "No results";
  const query = opts.query ?? "";
  const itemAttr = normalizeItemAttr(opts.itemAttr);
  const items = filterPickerItems(opts.items, query);

  let activeIndex = items.findIndex((item) => item.active === true);
  if (activeIndex < 0 && items.length > 0) activeIndex = 0;

  const activeDescendant =
    activeIndex >= 0 ? ` aria-activedescendant="${escapeHtml(listId)}-option-${activeIndex}"` : "";

  return `<div class="searchable-picker" data-picker-root>
    <div class="picker-header">
      <div class="picker-title-row">
        <span class="picker-title">${escapeHtml(opts.title)}</span>
      </div>
      ${opts.headerHtml ?? ""}
      <div class="picker-search-row">
        <input class="picker-search" type="search" role="searchbox" aria-label="${escapeHtml(opts.title)}" aria-controls="${escapeHtml(listId)}"${activeDescendant} placeholder="${escapeHtml(placeholder)}" value="${escapeHtml(query)}" autocomplete="off" spellcheck="false" data-picker-search />
      </div>
    </div>
    ${renderPickerList(items, activeIndex, emptyText, listId, itemAttr, opts.title)}
    ${opts.footerHtml ? `<div class="picker-footer">${opts.footerHtml}</div>` : ""}
  </div>`;
}

export function mountSearchablePicker(
  container: HTMLElement,
  opts: MountSearchablePickerOptions,
): void {
  const initialQuery = opts.query ?? "";
  const itemAttr = normalizeItemAttr(opts.itemAttr);
  const emptyText = opts.emptyText ?? "No results";

  container.innerHTML = renderSearchablePickerMarkup({ ...opts, query: initialQuery });

  const root = container.querySelector<HTMLElement>("[data-picker-root]");
  const input = container.querySelector<HTMLInputElement>("[data-picker-search]");
  const list = container.querySelector<HTMLElement>("[data-picker-list]");
  if (!root || !input || !list) return;

  const listId = list.id || `picker-list-${++pickerRenderSequence}`;
  if (!list.id) list.id = listId;

  const defaultActiveId = opts.items.find((item) => item.active === true)?.id;
  let filtered = filterPickerItems(opts.items, initialQuery);

  const defaultActiveIndex = (): number => {
    if (filtered.length === 0) return -1;
    if (defaultActiveId) {
      const found = filtered.findIndex((item) => item.id === defaultActiveId);
      if (found >= 0) return found;
    }
    return 0;
  };

  let activeIndex = defaultActiveIndex();

  const renderList = (): void => {
    list.innerHTML = renderPickerList(
      filtered,
      activeIndex,
      emptyText,
      listId,
      itemAttr,
      opts.title,
    );
    if (activeIndex >= 0) {
      input.setAttribute("aria-activedescendant", `${listId}-option-${activeIndex}`);
      const activeOption = list.querySelector<HTMLElement>(
        `[data-picker-index="${activeIndex}"]`,
      );
      activeOption?.scrollIntoView?.({ block: "nearest" });
    } else {
      input.removeAttribute("aria-activedescendant");
    }
  };

  input.addEventListener("input", () => {
    filtered = filterPickerItems(opts.items, input.value);
    activeIndex = defaultActiveIndex();
    renderList();
  });

  root.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (filtered.length === 0) return;
      event.preventDefault();
      const delta = event.key === "ArrowDown" ? 1 : -1;
      activeIndex = Math.max(0, Math.min(filtered.length - 1, activeIndex + delta));
      renderList();
      return;
    }

    if (event.key === "Enter") {
      const item = filtered[activeIndex];
      if (!item) return;
      event.preventDefault();
      opts.onSelect(item, event);
      return;
    }

    if (event.key === "Escape") {
      event.preventDefault();
      if (input.value) {
        input.value = "";
        filtered = filterPickerItems(opts.items, "");
        activeIndex = defaultActiveIndex();
        renderList();
      } else if (opts.onEscape) {
        opts.onEscape();
      } else if (typeof CustomEvent !== "undefined") {
        container.dispatchEvent(new CustomEvent("picker-escape", { bubbles: true }));
      }
    }
  });

  list.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    const option =
      target && typeof target.closest === "function"
        ? (target.closest('[role="option"]') as HTMLElement | null)
        : null;
    if (!option || !list.contains(option)) return;

    const index = Number(option.getAttribute("data-picker-index"));
    const item = Number.isInteger(index) ? filtered[index] : undefined;
    if (!item) return;

    activeIndex = index;
    renderList();
    opts.onSelect(item, event);
  });
}
