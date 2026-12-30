// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Diff review surface with truthful old/new line numbers.

import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import type { DiffLineView, UiState, WorkspaceBaselineView } from "../state/types";

function shortHead(head: string | undefined): string {
  const value = String(head ?? "").trim();
  if (!value) return "";
  return value.length > 12 ? value.slice(0, 12) : value;
}

function baselineSummary(baseline: WorkspaceBaselineView): string {
  if (!baseline.git) return t("diff.baselineNoGit");
  const branch = baseline.branch?.trim() || t("diff.baselineUnknown");
  const head = shortHead(baseline.head);
  const dirtyKnown = baseline.dirty_state_known !== false;
  let dirtyLabel: string;
  if (!dirtyKnown) {
    dirtyLabel = t("diff.baselineDirtyUnknown");
  } else {
    const dirty = baseline.dirty_files.length;
    if (baseline.dirty_paths_truncated) {
      dirtyLabel = t("diff.baselineDirtyAtLeast", { count: dirty });
    } else {
      dirtyLabel =
        dirty === 1
          ? t("diff.baselineDirtyOne")
          : t("diff.baselineDirtyMany", { count: dirty });
    }
  }
  return head
    ? t("diff.baselineSummary", { branch, head, dirty: dirtyLabel })
    : t("diff.baselineSummaryNoHead", { branch, dirty: dirtyLabel });
}

function renderBaselineBanner(state: UiState): string {
  const baseline = state.workspaceBaseline;
  if (!baseline) return "";
  return `
    <div class="diff-baseline" data-workspace-baseline="1">
      <span class="diff-baseline-label">${escapeHtml(t("diff.baselineLabel"))}</span>
      <span class="diff-baseline-value">${escapeHtml(baselineSummary(baseline))}</span>
    </div>`;
}

export function renderDiffPanel(state: UiState): string {
  const baselineBanner = renderBaselineBanner(state);
  if (state.diff.length === 0) {
    return `${baselineBanner}<div class="empty">${escapeHtml(t("diff.noChanges"))}<br/><span>${escapeHtml(t("diff.emptyHint"))}</span></div>`;
  }
  const toolbar = `
    <div class="diff-toolbar">
      <button type="button" class="ghost-button ${state.diffMode === "unified" ? "active" : ""}" data-diff-mode="unified">${escapeHtml(t("diff.unified"))}</button>
      <button type="button" class="ghost-button ${state.diffMode === "split" ? "active" : ""}" data-diff-mode="split">${escapeHtml(t("diff.split"))}</button>
      <button type="button" class="ghost-button" data-diff-copy="1">${escapeHtml(t("diff.copy"))}</button>
      <button type="button" class="ghost-button danger" data-diff-revert="1" title="${escapeHtml(t("diff.rejectTitle"))}">${escapeHtml(t("diff.rejectEdit"))}</button>
    </div>
    <div class="diff-file-row">
      <span class="diff-file">${escapeHtml(state.diffPath ?? t("diff.editedFile"))}</span>
      <input id="diff-filter" aria-label="${escapeHtml(t("diff.filterPlaceholder"))}" placeholder="${escapeHtml(t("diff.filterPlaceholder"))}" value="${escapeHtml(state.diffFilter)}" />
    </div>`;
  const needle = state.diffFilter.trim().toLowerCase();
  const visible = state.diff.map((line) => line).filter((line) => !needle || line.text.toLowerCase().includes(needle));
  if (state.diffMode === "unified") {
    return baselineBanner + toolbar + `<div class="diff-view">${visible.map((line) => diffLine(line)).join("")}</div>`;
  }
  const sides = diffSides(visible);
  return baselineBanner + toolbar + `<div class="diff-split">
    <div class="diff-view"><div class="diff-split-head">${escapeHtml(t("diff.before"))}</div>${sides.left.map((line) => diffLine(line, "left")).join("")}</div>
    <div class="diff-view"><div class="diff-split-head">${escapeHtml(t("diff.after"))}</div>${sides.right.map((line) => diffLine(line, "right")).join("")}</div>
  </div>`;
}

export function diffSides(lines: DiffLineView[]): { left: DiffLineView[]; right: DiffLineView[] } {
  const left: DiffLineView[] = [];
  const right: DiffLineView[] = [];
  let removed: DiffLineView[] = [];
  let added: DiffLineView[] = [];
  const blank = (): DiffLineView => ({ marker: " ", text: "", oldLine: null, newLine: null });
  const flush = () => {
    const count = Math.max(removed.length, added.length);
    for (let index = 0; index < count; index += 1) {
      left.push(removed[index] ?? blank());
      right.push(added[index] ?? blank());
    }
    removed = [];
    added = [];
  };
  for (const line of lines) {
    if (line.marker === "-") removed.push(line);
    else if (line.marker === "+") added.push(line);
    else {
      flush();
      left.push(line);
      right.push(line);
    }
  }
  flush();
  return { left, right };
}

export function diffLine(line: DiffLineView, side: "left" | "right" = "left"): string {
  const kind = line.marker === "+" ? "add" : line.marker === "-" ? "del" : "ctx";
  const oldNumber = side === "left" ? line.oldLine ?? "" : "";
  const newNumber = side === "right" ? line.newLine ?? "" : "";
  return `<div class="diff-line ${kind}"><span class="ln">${oldNumber}</span><span class="ln new">${newNumber}</span><span class="marker">${escapeHtml(line.marker === " " ? "" : line.marker)}</span><span>${escapeHtml(line.text)}</span></div>`;
}
