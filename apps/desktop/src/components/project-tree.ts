// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Project-grouped workspace tree.

import { t } from "../i18n";
import { escapeHtml, relativeTime, sessionDisplayTitle, workspaceName } from "../lib/format";
import { workspaceEnvironmentBadge } from "../state/environments";
import { dismissedProjects } from "../state/store";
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
  const entries = [...byPath.entries()]
    .filter(([path]) => !dismissedProjects.has(path))
    .slice(0, 8);
  return entries.map(([path, sessions]) => {
    const active = path === state.cwd;
    const expanded = active && !collapsed.has(path);
    const envBadge = workspaceEnvironmentBadge(path);
    const name = workspaceName(path);
    const newSessionLabel = t("project.newSessionIn", { project: name });
    return `<div class="project-node ${active ? "active" : ""}" data-project-node="${escapeHtml(path)}">
      <div class="project-row">
        <button class="project-node-head ${active ? "active" : ""}" data-tree-project="${escapeHtml(path)}" aria-expanded="${expanded}" title="${escapeHtml(`${name} · ${envBadge}`)}">
          <span class="tree-caret">${expanded ? "▾" : "▸"}</span>
          <span class="tree-folder" aria-hidden="true">▰</span>
          <span class="session-name">${escapeHtml(name)}</span>
          <span class="env-badge" data-env-badge title="${escapeHtml(envBadge)}">${escapeHtml(envBadge)}</span>
          <span class="tree-count" title="${escapeHtml(String(sessions.length))}">${sessions.length}</span>
        </button>
        <span class="project-row-actions">
          <button type="button" class="project-action icon-button compact" data-project-new-session="${escapeHtml(path)}" title="${escapeHtml(newSessionLabel)}" aria-label="${escapeHtml(newSessionLabel)}">＋</button>
          <button type="button" class="project-action icon-button compact" data-project-menu="${escapeHtml(path)}" title="${escapeHtml(t("project.menu"))}" aria-label="${escapeHtml(t("project.menu"))}" aria-haspopup="menu">⋯</button>
        </span>
      </div>
      ${expanded ? `<div class="project-children">${sessions.slice(0, 8).map((session) => {
        const displayTitle = sessionDisplayTitle(session.title, path, t("chrome.newSessionLower"));
        return `<div class="session-row ${session.id === state.session ? "active" : ""}" data-session-node="${escapeHtml(session.id)}">
          <button class="session-link ${session.id === state.session ? "active" : ""}" data-tree-session="${escapeHtml(session.id)}" title="${escapeHtml(displayTitle)}" aria-label="${escapeHtml(displayTitle)}">
            <span class="activity-dot ${session.status === "active" ? "active" : ""}"></span>
            <span class="session-name">${escapeHtml(displayTitle)}</span>
            <span class="session-time">${relativeTime(session.updated_at ? Date.parse(session.updated_at) : null)}</span>
          </button>
          <button type="button" class="session-rename icon-button compact" data-session-rename="${escapeHtml(session.id)}" title="${escapeHtml(t("session.rename"))}" aria-label="${escapeHtml(t("session.rename"))}">✎</button>
          <button type="button" class="session-more icon-button compact" data-session-menu="${escapeHtml(session.id)}" title="${escapeHtml(t("session.menu"))}" aria-label="${escapeHtml(t("session.menu"))}" aria-haspopup="menu">⋯</button>
        </div>`;
      }).join("") || `<div class="hint" style="padding:4px 6px">${escapeHtml(t("projectTree.noRecent"))}</div>`}</div>` : ""}
    </div>`;
  }).join("") + `<button class="popover-item" data-action="pick-folder" style="margin-top:2px">${escapeHtml(t("sidebar.openFolder"))}</button>`;
}
