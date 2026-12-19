// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! One-click raw configuration modal and system-open bridges.
//!
//! The raw editor talks to the allowlisted daemon endpoint
//! `/api/v1/config/raw?kind=mcp|plugins|providers`; the system-open bridge
//! delegates to the allowlisted Tauri command `open_config_path`.

import { apiGet, apiPut, isTauri, openConfigPath } from "../api/client";
import { t } from "../i18n";
import { escapeHtml, type Json } from "../lib/format";
import { state } from "../state/store";
import { activeModalCard, closeTopDialog, showModal } from "./modals";

export function applyMcpAuthVisibility(form: HTMLFormElement | null): void {
  if (!form) return;
  const mode = form.querySelector<HTMLSelectElement>("#mcp-auth-mode, [data-mcp-auth-mode]")?.value ?? "none";
  form.querySelectorAll<HTMLElement>("[data-mcp-auth-field]").forEach((field) => {
    field.hidden = field.dataset.mcpAuthField !== mode;
  });
}

export function selectMcpTab(form: HTMLFormElement | null, tab: string): void {
  if (!form) return;
  const normalized = tab === "remote" ? "remote" : "stdio";
  const transport = form.querySelector<HTMLInputElement>("[data-mcp-transport]");
  if (transport) transport.value = normalized;
  form.querySelectorAll<HTMLElement>("[data-mcp-tab]").forEach((button) => {
    const active = button.dataset.mcpTab === normalized;
    button.classList.toggle("active", active);
    button.setAttribute("aria-selected", String(active));
  });
  form.querySelectorAll<HTMLElement>("[data-mcp-fields]").forEach((fields) => {
    fields.hidden = fields.dataset.mcpFields !== normalized;
  });
  form.querySelectorAll<HTMLElement>("[data-mcp-advanced-fields]").forEach((fields) => {
    fields.hidden = fields.dataset.mcpAdvancedFields !== normalized;
  });
  applyMcpAuthVisibility(form);
}

export async function openConfigTarget(
  kind: string,
  toast: (message: string) => void,
  options: { cwd?: string; pathHint?: string } = {},
): Promise<void> {
  if (isTauri()) {
    try {
      const path = await openConfigPath(kind, options.cwd ?? state.cwd);
      if (path) toast(t("mcp.openedPath", { path }));
      return;
    } catch (error) {
      toast(t("mcp.openFailed", { error: String(error) }));
      return;
    }
  }
  const path = options.pathHint || kind;
  if (kind.endsWith("_file")) toast(t("mcp.editorUnavailable", { path }));
  else toast(t("mcp.folderUnavailable", { path }));
}

export async function openRawConfigModal(
  kind: string,
  toast: (message: string) => void,
): Promise<void> {
  const raw = await apiGet<Json>(`/api/v1/config/raw?kind=${encodeURIComponent(kind)}`);
  const content = String(raw.content ?? raw.text ?? JSON.stringify(raw, null, 2));
  const path = String(raw.path ?? kind);
  const format = String(raw.format ?? "json").toUpperCase();
  const label = kind === "mcp" ? "MCP" : kind === "plugins" ? t("settings.tab.plugins") : t("settings.tab.providers");
  showModal(
    `<div class="raw-config-modal" data-raw-config-kind="${escapeHtml(kind)}">
      <div class="settings-row">
        <div>
          <h2>${escapeHtml(t("mcp.rawConfigTitle"))} · ${escapeHtml(label)}</h2>
          <p class="hint raw-config-path">${escapeHtml(path)}</p>
        </div>
        <span class="badge">${escapeHtml(format)}</span>
      </div>
      <textarea id="raw-config-editor" class="raw-config-editor" rows="18" spellcheck="false" aria-label="${escapeHtml(t("mcp.rawConfigTitle"))}">${escapeHtml(content)}</textarea>
      <div id="raw-config-error" class="hint raw-config-error" role="alert"></div>
      <div class="modal-actions">
        <button type="button" class="ghost-button" id="raw-config-system-open">${escapeHtml(t("mcp.openInEditor"))}</button>
        <button type="button" class="ghost-button" data-close-modal="1">${escapeHtml(t("common.cancel"))}</button>
        <button type="button" class="primary-button" id="raw-config-save">${escapeHtml(t("mcp.save"))}</button>
      </div>
    </div>`,
    true,
  );

  const scope: HTMLElement | Document = activeModalCard() ?? document;
  scope.querySelector("#raw-config-system-open")?.addEventListener("click", async () => {
    let targetKind = "mcp_file";
    if (kind === "plugins") targetKind = "plugins_file";
    else if (kind === "providers") targetKind = "providers_file";
    await openConfigTarget(targetKind, toast, { pathHint: path });
  });

  scope.querySelector("#raw-config-save")?.addEventListener("click", async () => {
    const editor = scope.querySelector<HTMLTextAreaElement>("#raw-config-editor");
    const errorEl = scope.querySelector<HTMLElement>("#raw-config-error");
    const save = scope.querySelector<HTMLButtonElement>("#raw-config-save");
    if (!editor) return;
    if (errorEl) errorEl.textContent = "";
    if (save) save.disabled = true;
    try {
      await apiPut("/api/v1/config/raw", { kind, content: editor.value });
      toast(t("mcp.rawConfigSaved"));
      closeTopDialog();
      if (kind === "mcp") {
        const { refreshMcp } = await import("../state/actions");
        await refreshMcp();
      } else if (kind === "plugins") {
        const { loadExtensions } = await import("../state/actions");
        await loadExtensions();
      } else if (kind === "providers") {
        const { loadProvidersManage } = await import("../state/actions");
        await loadProvidersManage();
      }
      (window as unknown as { __fcodeRenderShellView?: () => void }).__fcodeRenderShellView?.();
    } catch (error) {
      if (errorEl) errorEl.textContent = String(error);
    } finally {
      if (save) save.disabled = false;
    }
  });
}
