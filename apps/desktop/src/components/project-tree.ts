// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Project-grouped workspace tree.

import { t } from "../i18n";
import { escapeHtml, relativeTime, workspaceName } from "../lib/format";
import { workspaceEnvironmentBadge } from "../state/environments";
import type { SessionRow, UiState } from "../state/types";

export function projectTreeMarkup(state: UiState, collapsed: Set<string>): string {
  const byPath = new Map<string, SessionRow[]>();
  for (const session of state.sessions.filter((row) => !row.title.startsWith("swarm "))) {
    const cwd = session.cwd ?? state.cwd;
    const group = byPath.get(cwd) ?? [];
    group.push(session);
    byPath.set(cwd, group);
  }
  if (!byPath.has(state.cwd) && state.cwd) byPath.set(state.cwd, []);
  const entries = [...byPath.entries()].slice(0, 8);
  return entries.map(([path, sessions]) => {
    const active = path === state.cwd;
    const expanded = active && !collapsed.has(path);
    const envBadge = workspaceEnvironmentBadge(path);
    return `<div class="project-node">
      <button class="project-node-head ${active ? "active" : ""}" data-tree-project="${escapeHtml(path)}" aria-expanded="${expanded}" title="${escapeHtml(envBadge)}">
        <span class="tree-caret">${expanded ? "▾" : "▸"}</span>
        <span class="tree-folder">▰</span>
        <span class="session-name">${escapeHtml(workspaceName(path))}</span>
        <span class="env-badge">${escapeHtml(envBadge)}</span>
        <span class="tree-count">${sessions.length}</span>
      </button>
      ${expanded ? `<div class="project-children">${sessions.slice(0, 6).map((session) => `
        <button class="session-link ${session.id === state.session ? "active" : ""}" data-tree-session="${escapeHtml(session.id)}">
          <span class="activity-dot ${session.status === "active" ? "active" : ""}"></span>
          <span class="session-name">${escapeHtml(session.title)}</span>
          <span class="session-time">${relativeTime(session.updated_at ? Date.parse(session.updated_at) : null)}</span>
        </button>`).join("") || `<div class="hint" style="padding:4px 6px">${escapeHtml(t("projectTree.noRecent"))}</div>`}</div>` : ""}
    </div>`;
  }).join("") + `<button class="popover-item" data-action="pick-folder" style="margin-top:2px">${escapeHtml(t("sidebar.openFolder"))}</button>`;
}
