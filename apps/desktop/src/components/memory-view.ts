// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Workspace memory page: search, add, inspect, and delete semantic entries.

import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import type { UiState } from "../state/types";

export function renderMemoryPage(state: UiState): string {
  const query = (state.memoryFilter ?? "").trim().toLowerCase();
  const entries = Array.isArray(state.memory) ? state.memory : [];
  const filtered = entries.filter((item: any) => {
    if (!query) return true;
    const hay = `${item?.content ?? ""} ${item?.layer ?? ""} ${item?.id ?? ""}`.toLowerCase();
    return hay.includes(query);
  });
  const rows = filtered
    .map((item: any) => {
      const layer = String(item?.layer ?? "semantic");
      const id = String(item?.id ?? "");
      const content = String(item?.content ?? "");
      return `<article class="memory-item memory-card" data-memory-id="${escapeHtml(id)}">
        <div class="memory-card-head">
          <span class="badge">${escapeHtml(layer)}</span>
          <span class="meta" title="${escapeHtml(id)}">${escapeHtml(id)}</span>
          <button type="button" class="ghost-button small danger" data-action="memory-delete" data-id="${escapeHtml(id)}">${escapeHtml(t("memory.delete"))}</button>
        </div>
        <div class="content">${escapeHtml(content)}</div>
      </article>`;
    })
    .join("");
  return `<div class="shell-page memory-page">
    <div class="settings-row memory-page-header">
      <div>
        <h2>${escapeHtml(t("memory.title"))}</h2>
        <p class="hint">${escapeHtml(t("memory.pageSubtitle"))}</p>
      </div>
      <button type="button" class="ghost-button" data-action="refresh-memory">${escapeHtml(t("memory.refresh"))}</button>
    </div>
    <div class="memory-toolbar">
      <input id="memory-search-input" type="search" data-memory-search value="${escapeHtml(state.memoryFilter ?? "")}" placeholder="${escapeHtml(t("memory.searchPlaceholder"))}" aria-label="${escapeHtml(t("memory.search"))}" spellcheck="false">
      <span class="hint">${escapeHtml(t("memory.count", { count: filtered.length }))}</span>
    </div>
    <form id="memory-remember-form" class="memory-add-form">
      <label class="sr-only" for="memory-content">${escapeHtml(t("memory.contentPlaceholder"))}</label>
      <textarea id="memory-content" rows="2" placeholder="${escapeHtml(t("memory.contentPlaceholder"))}"></textarea>
      <button type="submit" class="primary-button">${escapeHtml(t("memory.new"))}</button>
    </form>
    <div class="memory-list">${rows || `<div class="empty">${escapeHtml(t("memory.emptyWorkspace"))}</div>`}</div>
  </div>`;
}
