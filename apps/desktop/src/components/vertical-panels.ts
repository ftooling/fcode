// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Safe, escaped declarative vertical panel renderer (schema_version 1).
//! No plugin HTML, CSS, or JavaScript is ever interpreted.

import { t } from "../i18n";
import { escapeHtml, type Json } from "../lib/format";
import { state } from "../state/store";

type PanelLike = {
  id?: string;
  title?: string;
  kind?: string;
  slot?: string;
  actions?: Array<{ id?: string; label?: string; command?: string; args?: string[] }>;
};

export function activeVerticalPack(): any | null {
  return (state as any).activeVertical ?? null;
}

export function activeVerticalPanels(slot: string): PanelLike[] {
  const pack = activeVerticalPack();
  const panels = Array.isArray(pack?.panels) ? (pack.panels as PanelLike[]) : [];
  return panels.filter((panel) => panel.slot === slot);
}

function toneClass(tone: unknown): string {
  const value = String(tone ?? "neutral");
  return ["neutral", "accent", "ok", "warn", "danger"].includes(value) ? value : "neutral";
}

function panelActionsHtml(panel: PanelLike, payloadActions?: Json[]): string {
  const fromPayload = Array.isArray(payloadActions) ? payloadActions : [];
  const declared = Array.isArray(panel.actions) ? panel.actions : [];
  const actions = fromPayload.length > 0 ? fromPayload : declared;
  if (actions.length === 0) return "";
  const buttons = actions
    .map((raw: any) => {
      const id = String(raw?.id ?? "");
      const label = String(raw?.label ?? id);
      const command = String(raw?.command ?? "");
      const args = Array.isArray(raw?.args) ? raw.args.map(String) : [];
      if (!command) return "";
      return `<button type="button" class="ghost-button small vertical-action" data-vertical-action="${escapeHtml(id)}" data-vertical-command="${escapeHtml(command)}" data-vertical-args="${escapeHtml(JSON.stringify(args))}">${escapeHtml(label)}</button>`;
    })
    .filter(Boolean)
    .join("");
  return buttons ? `<div class="vertical-panel-actions">${buttons}</div>` : "";
}

/** Render one validated panel object safely. */
export function renderPanelPayload(panel: PanelLike, data: Json | undefined, error?: string): string {
  const id = String(panel.id ?? "");
  const title = String(panel.title ?? id);
  const kind = String(panel.kind ?? "");
  const cached = (state as any).verticalPanelData?.[id] as { loading?: boolean } | undefined;
  const header = `<div class="vertical-panel-head"><strong>${escapeHtml(title)}</strong><span class="vertical-panel-kind">${escapeHtml(kind)}</span><button type="button" class="ghost-button small" data-vertical-refresh="${escapeHtml(id)}" aria-label="${escapeHtml(t("vertical.refresh", { title }))}">${escapeHtml(t("common.refresh") || "Refresh")}</button></div>`;
  if (error) {
    return `<section class="vertical-panel" data-vertical-panel="${escapeHtml(id)}" data-panel-kind="${escapeHtml(kind)}" aria-label="${escapeHtml(title)}">${header}<div class="vertical-panel-error" role="alert">${escapeHtml(error)}</div></section>`;
  }
  if (cached?.loading && (!data || typeof data !== "object")) {
    return `<section class="vertical-panel" data-vertical-panel="${escapeHtml(id)}" data-panel-kind="${escapeHtml(kind)}" aria-label="${escapeHtml(title)}" aria-busy="true">${header}<div class="vertical-panel-empty">${escapeHtml(t("vertical.loading"))}</div></section>`;
  }
  if (!data || typeof data !== "object") {
    return `<section class="vertical-panel" data-vertical-panel="${escapeHtml(id)}" data-panel-kind="${escapeHtml(kind)}" aria-label="${escapeHtml(title)}">${header}<div class="vertical-panel-empty">${escapeHtml(t("vertical.noData"))}</div>${panelActionsHtml(panel)}</section>`;
  }
  const object = data as Record<string, any>;
  let body = "";
  if (kind === "status_ledger") {
    const badge = object.badge && typeof object.badge === "object"
      ? `<span class="vertical-badge-tone ${toneClass(object.badge.tone)}">${escapeHtml(String(object.badge.label ?? ""))}</span>`
      : "";
    const items = (Array.isArray(object.items) ? object.items : [])
      .map((item: any) => `<div class="vertical-ledger-row tone-${toneClass(item?.tone)}"><span>${escapeHtml(String(item?.label ?? ""))}</span><strong>${escapeHtml(String(item?.value ?? ""))}</strong></div>`)
      .join("");
    body = `${badge}<div class="vertical-ledger">${items || `<div class="vertical-panel-empty">${escapeHtml(String(object.empty_text ?? "No items"))}</div>`}</div>`;
  } else if (kind === "key_value") {
    const entries = (Array.isArray(object.entries) ? object.entries : [])
      .map((entry: any) => `<div class="vertical-kv-row"><span>${escapeHtml(String(entry?.key ?? ""))}</span><strong>${escapeHtml(String(entry?.value ?? ""))}</strong></div>`)
      .join("");
    body = `<div class="vertical-kv">${entries || `<div class="vertical-panel-empty">${escapeHtml(t("vertical.noEntries"))}</div>`}</div>`;
  } else if (kind === "table") {
    const columns = (Array.isArray(object.columns) ? object.columns : []).map((column: any) => `<th>${escapeHtml(String(column))}</th>`).join("");
    const rows = (Array.isArray(object.rows) ? object.rows : [])
      .map((row: any) => {
        const cells = (Array.isArray(row) ? row : []).map((cell: any) => `<td>${escapeHtml(String(cell))}</td>`).join("");
        return `<tr>${cells}</tr>`;
      })
      .join("");
    body = rows
      ? `<div class="vertical-table-wrap"><table class="vertical-table"><thead><tr>${columns}</tr></thead><tbody>${rows}</tbody></table></div>`
      : `<div class="vertical-panel-empty">${escapeHtml(String(object.empty_text ?? t("vertical.noRows")))}</div>`;
  } else if (kind === "log_stream") {
    const lines = (Array.isArray(object.lines) ? object.lines : [])
      .map((line: any) => {
        const level = String(line?.level ?? "info");
        const safeLevel = ["info", "warn", "error"].includes(level) ? level : "info";
        return `<div class="vertical-log-line level-${safeLevel}"><span class="vertical-log-ts">${escapeHtml(String(line?.ts ?? ""))}</span><span class="vertical-log-level">${escapeHtml(safeLevel)}</span><span>${escapeHtml(String(line?.text ?? ""))}</span></div>`;
      })
      .join("");
    body = `<div class="vertical-log">${lines || `<div class="vertical-panel-empty">${escapeHtml(t("vertical.noLogLines"))}</div>`}</div>`;
  } else if (kind === "action_bar") {
    body = panelActionsHtml(panel, Array.isArray(object.actions) ? object.actions : undefined);
  } else {
    body = `<div class="vertical-panel-error">${escapeHtml(t("vertical.unsupportedKind"))}</div>`;
  }
  const actions = kind === "action_bar" ? "" : panelActionsHtml(panel);
  return `<section class="vertical-panel" data-vertical-panel="${escapeHtml(id)}" data-panel-kind="${escapeHtml(kind)}" aria-label="${escapeHtml(title)}">${header}${body}${actions}</section>`;
}

export function renderPanelSlot(slot: string): string {
  const panels = activeVerticalPanels(slot);
  if (panels.length === 0) return "";
  return panels
    .map((panel) => {
      const id = String(panel.id ?? "");
      const cached = (state as any).verticalPanelData?.[id] as { data?: Json; error?: string; loading?: boolean } | undefined;
      return renderPanelPayload(panel, cached?.data, cached?.error);
    })
    .join("");
}
