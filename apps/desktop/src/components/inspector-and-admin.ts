// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Inspector drawer rendering and event delegation for Admin/Wizard/Studio overlays.

import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { apiDelete, apiGet, apiPatch, apiPost, isTauri, openExternalUrl } from "../api/client";
import { applyMcpAuthVisibility, openConfigTarget, openRawConfigModal, selectMcpTab } from "./raw-config";
import { isLocale, t } from "../i18n";
import { escapeHtml, formatId, workspaceName, type Json } from "../lib/format";
import { THEME_OPTIONS, type ThemeId } from "../lib/themes";
import {
  applyAutomationDraftAction,
  applyUpdate,
  copySystemInfo,
  fetchSystemInfo,
  fetchUpdateStatus,
  loadExtensions,
  loadMemory,
  loadProviderCatalog,
  loadProviderLocalProbe,
  loadProvidersManage,
  loadTelemetrySummary,
  patchSettings,
  planAutomationNl,
  refreshCatalog,
  refreshMcp,
  refreshSchedules,
  restartToUpdate,
  switchLocale,
  switchModel,
  systemInfoMarkdown,
  updateDiagnostics,
  addSessionNote,
  loadSessionNotes,
} from "../state/actions";
import { state } from "../state/store";
import { renderAutomationsStudioModal } from "./automations";
import { renderDiffPanel } from "./diff";
import {
  activeVerticalPanels,
  renderPanelSlot,
  renderSettingsFormMarkup,
  renderStatusPillsMarkup,
} from "./vertical-panels";
import { attachImagePath, isImagePath } from "./image-attachments";
import { openImporterModal } from "./importer-modal";
import {
  activeModalCard,
  closeModal,
  ensureNestedModal,
  refreshModal,
  showConfirmModal,
  showModal,
} from "./modals";

import { renderProviderWizardModal } from "./provider-wizard";
import { renderSettingsHubModal } from "./settings-view";
import { renderMissionControl } from "./swarm";
import { openReleaseNotesModal, openUpdaterModal } from "./updater-modal";

/** Open the managed software-update modal from any shell/modal trigger. */
export function openUpdaterModalDialog(): void {
  openUpdaterModal(
    () => fetchUpdateStatus(true),
    () => applyUpdate(),
  );
}

/** Shared inline/modal form handler so Enter in inline views never reloads the SPA. */
export async function handleSharedFormSubmit(
  form: HTMLFormElement,
  ctx: {
    toast: (msg: string) => void;
    onAfterChange: () => void;
  },
): Promise<boolean> {
  if (form.id === "memory-search-form") {
    const query = form.querySelector<HTMLInputElement>("#memory-search")?.value.trim() ?? "";
    const url = query
      ? `/api/v1/memory?layer=semantic&limit=40&q=${encodeURIComponent(query)}`
      : "/api/v1/memory?layer=semantic&limit=40";
    const res = await apiGet<{ items?: Json[] }>(url);
    state.memory = Array.isArray(res.items) ? res.items : [];
    ctx.onAfterChange();
    return true;
  }
  if (form.id === "memory-remember-form") {
    const input = form.querySelector<HTMLTextAreaElement>("#memory-content");
    const content = input?.value.trim() ?? "";
    if (!content) return true;
    await apiPost("/api/v1/memory", { layer: "semantic", content });
    if (input) input.value = "";
    await loadMemory();
    ctx.toast(t("memory.saved"));
    ctx.onAfterChange();
    return true;
  }
  if (form.id === "note-create-form") {
    const title = form.querySelector<HTMLInputElement>("#note-title")?.value ?? "";
    const body = form.querySelector<HTMLTextAreaElement>("#note-body")?.value ?? "";
    if (!title.trim() && !body.trim()) return true;
    const saved = await addSessionNote(title, body);
    if (saved) {
      const current = document.querySelector<HTMLFormElement>("#note-create-form");
      current?.reset();
      await loadSessionNotes();
      ctx.onAfterChange();
    }
    return true;
  }
  if (form.id === "plugin-create-form") {
    const name = form.querySelector<HTMLInputElement>("input[name='name']")?.value.trim() ?? "";
    const template = form.querySelector<HTMLSelectElement>("select[name='template']")?.value ?? "statusline";
    if (!name) return true;
    await apiPost("/api/v1/plugins/create", { name, template });
    await loadExtensions();
    ctx.toast(t("toast.created", { name }));
    ctx.onAfterChange();
    return true;
  }
  if (form.id === "skill-create-form") {
    const name = form.querySelector<HTMLInputElement>("input[name='name']")?.value.trim() ?? "";
    const description = form.querySelector<HTMLInputElement>("input[name='description']")?.value.trim() ?? "";
    const scope = form.querySelector<HTMLSelectElement>("select[name='scope']")?.value ?? "workspace";
    if (!name) return true;
    try {
      await apiPost("/api/v1/skills", { name, description, scope, cwd: state.cwd });
      await loadExtensions();
      form.reset();
      ctx.toast(t("skills.added"));
      ctx.onAfterChange();
    } catch (error) {
      ctx.toast(t("skills.addFailedError", { error: String(error) }));
    }
    return true;
  }
  if (form.id.startsWith("automation-studio-nl-form")) {
    const input = form.querySelector<HTMLInputElement>("input[name='prompt']");
    const desc = input?.value.trim() ?? "";
    if (desc) {
      await planAutomationNl(desc);
      ctx.onAfterChange();
    }
    return true;
  }
  if (form.id === "telemetry-otlp-form") {
    const endpoint = form.querySelector<HTMLInputElement>("input[name='endpoint']")?.value.trim() ?? "";
    const optIn = Boolean(form.querySelector<HTMLInputElement>("input[name='opt_in']")?.checked);
    state.telemetryOtlpEndpoint = endpoint;
    state.telemetryEnabled = optIn;
    await patchSettings({ telemetry_otlp_endpoint: endpoint, telemetry_enabled: optIn });
    ctx.toast(t("toast.settingsSaved"));
    ctx.onAfterChange();
    return true;
  }
  if (form.id === "session-options-form") {
    const rawMcp = String(form.querySelector<HTMLTextAreaElement>("#session-mcp-servers")?.value ?? "").trim();
    let mcpServers: Json[] = [];
    if (rawMcp) {
      try {
        const parsed = JSON.parse(rawMcp) as unknown;
        if (!Array.isArray(parsed)) throw new Error("not an array");
        for (const entry of parsed) {
          if (!entry || typeof entry !== "object" || Array.isArray(entry)) throw new Error("entry");
          const record = entry as Record<string, unknown>;
          if (typeof record.name !== "string" || !record.name.trim()) throw new Error("name");
          const transport = typeof record.transport === "string" ? record.transport : "stdio";
          if (!["stdio", "streamable_http", "streamable-http", "http", "sse"].includes(transport)) {
            throw new Error("transport");
          }
          if (transport === "stdio") {
            if (typeof record.command !== "string" || !record.command.trim()) throw new Error("command");
          } else if (typeof record.url !== "string" || !record.url.trim()) {
            throw new Error("url");
          }
        }
        mcpServers = parsed as Json[];
      } catch {
        ctx.toast(t("session.optionsInvalidMcpEntry"));
        return true;
      }
    }
    const limit = (selector: string, min: number, max: number): number | null => {
      const raw = String(form.querySelector<HTMLInputElement | HTMLTextAreaElement>(selector)?.value ?? "").trim();
      if (!raw) return null;
      const parsed = Number(raw);
      if (!Number.isFinite(parsed)) return null;
      return Math.max(min, Math.min(max, Math.round(parsed)));
    };
    const promptAppend = String(form.querySelector<HTMLTextAreaElement>("#session-system-prompt-append")?.value ?? "").trim();
    if (new TextEncoder().encode(promptAppend).length > 32 * 1024) {
      ctx.toast(t("session.optionsPromptTooLong"));
      return true;
    }
    state.sessionRuntimeMode = String(form.querySelector<HTMLSelectElement>("#session-runtime-mode")?.value ?? "").trim();
    state.sessionSystemPromptAppend = promptAppend;
    state.sessionMaxSteps = limit("#session-max-steps", 4, 512);
    state.sessionMaxTokens = limit("#session-max-tokens", 1, 131072);
    state.sessionTrustMcp = Boolean(form.querySelector<HTMLInputElement>("#session-trust-mcp")?.checked);
    state.sessionMcpServers = mcpServers;
    state.turnMaxSteps = limit("#turn-max-steps", 4, 512);
    state.turnMaxTokens = limit("#turn-max-tokens", 1, 131072);
    state.turnModel = String(form.querySelector<HTMLInputElement>("#turn-model")?.value ?? "").trim();
    ctx.toast(t("session.optionsSaved"));
    ctx.onAfterChange();
    return true;
  }
  if (form.id === "mcp-form") {
    const fd = new FormData(form);
    const transport = String(fd.get("transport") || "stdio");
    const name = String(fd.get("name") || "").trim();
    if (!name) return true;
    const payload: Json = {
      name,
      transport,
      scope: String(fd.get("scope") || "global"),
      project: String(fd.get("project") || "").trim() || undefined,
    };
    if (transport === "stdio") {
      payload.command = String(fd.get("command") || "").trim();
      const argsRaw = String(fd.get("args") || "").trim();
      payload.args = argsRaw ? argsRaw.split(/[\s,]+/).filter(Boolean) : [];
      const envRaw = String(fd.get("env") || "").trim();
      if (envRaw) {
        try {
          payload.env = JSON.parse(envRaw);
        } catch {
          ctx.toast(t("mcp.envInvalid"));
          return true;
        }
      }
    } else {
      payload.url = String(fd.get("url") || "").trim();
      payload.auth_mode = String(fd.get("auth_mode") || "none");
      const token = String(fd.get("bearer_token") || "").trim();
      const oauthClient = String(fd.get("oauth_client_id") || "").trim();
      const headersRaw = String(fd.get("headers") || "").trim();
      if (payload.auth_mode === "bearer" && token) payload.bearer_token = token;
      if (payload.auth_mode === "oauth" && oauthClient) payload.oauth_client_id = oauthClient;
      if (payload.auth_mode === "headers") {
        try {
          const headers = headersRaw ? JSON.parse(headersRaw) : null;
          if (!headers || typeof headers !== "object" || Array.isArray(headers) || Object.keys(headers).length === 0) {
            ctx.toast(t("mcp.headersInvalid"));
            return true;
          }
          payload.headers = headers;
        } catch {
          ctx.toast(t("mcp.headersInvalid"));
          return true;
        }
      }
    }
    await apiPost("/api/v1/mcp", payload);
    ctx.toast(t("mcp.serverSaved", { name }));
    await refreshMcp();
    form.reset();
    selectMcpTab(form, "stdio");
    ctx.onAfterChange();
    return true;
  }
  return false;
}

/** Shared telemetry & automation click handler reused by modals and `#main-views`. */
export async function handleSharedShellAction(
  action: string | undefined,
  actionEl: HTMLElement | null,
  target: HTMLElement,
  root: HTMLElement,
  ctx: { toast: (msg: string) => void; onAfterChange: () => void },
): Promise<boolean> {
  if (!action) return false;
  if (action === "telemetry-export") {
    const data = await apiGet<Json>("/api/v1/telemetry/export?limit=100");
    const blob = new Blob([JSON.stringify(data, null, 2)], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `fcode-telemetry-${formatId(state.cwd || "export")}.json`;
    a.click();
    URL.revokeObjectURL(url);
    ctx.toast(t("toast.copied"));
    return true;
  }
  if (action === "telemetry-push") {
    const endpoint = root.querySelector<HTMLInputElement>("#telemetry-otlp-form input[name='endpoint']")?.value.trim() ?? "";
    await apiPost("/api/v1/telemetry/push", { endpoint: endpoint || null });
    ctx.toast("OTLP export queued");
    return true;
  }
  if (action === "use-automation-suggestion") {
    const sid = actionEl?.dataset.suggestionId ?? "";
    const input = root.querySelector<HTMLInputElement>('.automation-studio input[name="prompt"]');
    const promptEl = target.closest(".automation-suggestion-card")?.querySelector(".suggestion-prompt");
    if (input && promptEl) {
      input.value = promptEl.textContent ?? sid;
      input.focus();
    }
    return true;
  }
  if (action === "automation-apply") {
    const draftRoot = root.querySelector<HTMLElement>(".automation-draft");
    const draft: Json = {
      title: draftRoot?.querySelector<HTMLInputElement>('[data-field="title"]')?.value.trim() ?? "",
      cron: draftRoot?.querySelector<HTMLInputElement>('[data-field="cron"]')?.value.trim() ?? "0 9 * * 1-5",
      human_schedule: draftRoot?.querySelector<HTMLInputElement>('[data-field="human_schedule"]')?.value.trim() ?? "",
      prompt: draftRoot?.querySelector<HTMLTextAreaElement>('[data-field="prompt"]')?.value.trim() ?? "",
      model: draftRoot?.querySelector<HTMLInputElement>('[data-field="model"]')?.value.trim() || state.model,
      cwd: state.cwd,
    };
    await applyAutomationDraftAction(draft);
    ctx.onAfterChange();
    return true;
  }
  if (action === "automation-refine-chat") {
    const draftRoot = root.querySelector<HTMLElement>(".automation-draft");
    const desc = draftRoot?.querySelector<HTMLTextAreaElement>('[data-field="prompt"]')?.value.trim()
      || root.querySelector<HTMLInputElement>('.automation-studio input[name="prompt"]')?.value.trim()
      || "";
    if (desc) {
      await planAutomationNl(desc, undefined, true);
      ctx.onAfterChange();
    }
    return true;
  }
  if (action === "schedule-run") {
    const id = actionEl?.dataset.id ?? "";
    if (id) {
      await apiPost(`/api/v1/automations/${id}/run`, {});
      ctx.toast("Routine triggered");
      await refreshSchedules();
      ctx.onAfterChange();
    }
    return true;
  }
  if (action === "schedule-edit-planner") {
    const id = actionEl?.dataset.id ?? "";
    const existing = state.schedules.find((s) => s.id === id);
    if (existing) {
      await planAutomationNl(existing.prompt, id, false);
      ctx.onAfterChange();
    }
    return true;
  }
  if (action === "schedule-toggle") {
    const id = actionEl?.dataset.id ?? "";
    if (id) {
      await apiPost(`/api/v1/schedules/${id}/toggle`, {});
      await refreshSchedules();
      ctx.onAfterChange();
    }
    return true;
  }
  if (action === "schedule-remove") {
    const id = actionEl?.dataset.id ?? "";
    if (id) {
      showConfirmModal({
        title: t("common.delete"),
        message: "Delete this scheduled automation?",
        confirmLabel: t("common.delete"),
        onError: (err) => ctx.toast(String(err)),
        onConfirm: async () => {
          await apiDelete(`/api/v1/automations/${id}`).catch(() => apiDelete(`/api/v1/schedules/${id}`));
          await refreshSchedules();
          ctx.onAfterChange();
        },
      });
    }
    return true;
  }
  return false;
}

function renderSessionMcpInspector(): string {
  const view = state.sessionMcp;
  const servers = Array.isArray((view as any)?.servers) ? ((view as any).servers as Json[]) : [];
  const toolCount = Number((view as any)?.tool_count ?? 0);
  if (!state.session) {
    return `<div class="inspector-section" data-inspector-session-mcp>
      <h3>${escapeHtml(t("session.liveMcp"))}</h3>
      <div class="empty">${escapeHtml(t("sessionInfo.noSession"))}</div>
    </div>`;
  }
  const rows = servers.length === 0
    ? `<div class="empty">${escapeHtml(t("mcp.noConnectedTools"))}</div>`
    : servers.map((server) => {
        const name = String((server as any)?.name ?? "");
        const status = String((server as any)?.status ?? "connected");
        const errorText = String((server as any)?.error ?? "");
        if (status === "error") {
          return `<div class="session-mcp-server session-mcp-server-error" data-session-mcp-server="${escapeHtml(name)}" data-status="error">
            <div class="session-mcp-server-head">
              <strong>${escapeHtml(name)}</strong>
              <span class="hint error">${escapeHtml(t("status.error") || "error")}</span>
            </div>
            ${errorText ? `<div class="hint">${escapeHtml(errorText)}</div>` : ""}
          </div>`;
        }
        const transport = String((server as any)?.transport ?? "stdio");
        const trusted = Boolean((server as any)?.trusted);
        const names = Array.isArray((server as any)?.namespaced_tools)
          ? ((server as any).namespaced_tools as Json[])
          : Array.isArray((server as any)?.tools)
            ? ((server as any).tools as Json[])
            : [];
        const tools = names.map((tool) => `<code>${escapeHtml(String(tool ?? ""))}</code>`).join(" ");
        return `<div class="session-mcp-server" data-session-mcp-server="${escapeHtml(name)}">
          <div class="session-mcp-server-head">
            <strong>${escapeHtml(name)}</strong>
            <span class="hint">${escapeHtml(transport)} · ${escapeHtml(trusted ? t("session.liveMcpTrusted") : t("session.liveMcpUntrusted"))}</span>
          </div>
          <div class="session-mcp-tools">${tools}</div>
        </div>`;
      }).join("");
  const count = toolCount > 0 ? ` · ${escapeHtml(t("session.liveMcpTools", { count: toolCount }))}` : "";
  return `<div class="inspector-section" data-inspector-session-mcp>
    <h3>${escapeHtml(t("session.liveMcp"))}${count}</h3>
    ${rows}
  </div>`;
}

function renderSessionOptionsInspector(): string {
  const runtimes = ["", "approval-required", "auto-accept-edits", "auto", "full-access"];
  const runtimeOptions = runtimes
    .map((value) => `<option value="${escapeHtml(value)}" ${state.sessionRuntimeMode === value ? "selected" : ""}>${escapeHtml(value || t("session.runtimeModeDefault"))}</option>`)
    .join("");
  const mcpJson = state.sessionMcpServers.length > 0 ? JSON.stringify(state.sessionMcpServers, null, 2) : "";
  return `<div class="inspector-section" data-session-options-section>
    <h3>${escapeHtml(t("session.optionsTitle"))}</h3>
    <details class="advanced-session-options" data-session-options>
      <summary>${escapeHtml(t("session.optionsSummary"))}</summary>
      <p class="hint">${escapeHtml(t("session.optionsHint"))}</p>
      <form id="session-options-form" class="side-form session-options-form">
        <label for="session-runtime-mode">${escapeHtml(t("session.runtimeMode"))}</label>
        <select id="session-runtime-mode" name="runtime_mode">${runtimeOptions}</select>
        <label for="session-system-prompt-append">${escapeHtml(t("session.systemPromptAppend"))}</label>
        <textarea id="session-system-prompt-append" name="system_prompt_append" rows="2" placeholder="${escapeHtml(t("session.systemPromptPlaceholder"))}">${escapeHtml(state.sessionSystemPromptAppend)}</textarea>
        <div class="session-options-grid">
          <div>
            <label for="session-max-steps">${escapeHtml(t("session.maxSteps"))}</label>
            <input id="session-max-steps" name="max_steps" type="number" min="4" max="512" step="1" placeholder="64" value="${state.sessionMaxSteps === null ? "" : escapeHtml(String(state.sessionMaxSteps))}">
          </div>
          <div>
            <label for="session-max-tokens">${escapeHtml(t("session.maxTokens"))}</label>
            <input id="session-max-tokens" name="max_tokens" type="number" min="1" max="131072" step="1" placeholder="${escapeHtml(t("session.maxTokensPlaceholder"))}" value="${state.sessionMaxTokens === null ? "" : escapeHtml(String(state.sessionMaxTokens))}">
          </div>
        </div>
        <label class="session-option-check" for="session-trust-mcp">
          <input id="session-trust-mcp" name="trust_mcp" type="checkbox" ${state.sessionTrustMcp ? "checked" : ""}>
          <span>${escapeHtml(t("session.trustMcp"))}</span>
        </label>
        <label for="session-mcp-servers">${escapeHtml(t("session.mcpServers"))}</label>
        <textarea id="session-mcp-servers" name="mcp_servers" rows="3" spellcheck="false" placeholder='[{"name":"files","command":"fcode-mcp","args":["--preset","fcode-filesystem"]}]'>${escapeHtml(mcpJson)}</textarea>
        <div class="section-title"><span>${escapeHtml(t("session.turnOptionsTitle"))}</span></div>
        <div class="session-options-grid">
          <div>
            <label for="turn-max-steps">${escapeHtml(t("session.turnMaxSteps"))}</label>
            <input id="turn-max-steps" name="turn_max_steps" type="number" min="4" max="512" step="1" placeholder="64" value="${state.turnMaxSteps === null ? "" : escapeHtml(String(state.turnMaxSteps))}">
          </div>
          <div>
            <label for="turn-max-tokens">${escapeHtml(t("session.turnMaxTokens"))}</label>
            <input id="turn-max-tokens" name="turn_max_tokens" type="number" min="1" max="131072" step="1" placeholder="${escapeHtml(t("session.maxTokensPlaceholder"))}" value="${state.turnMaxTokens === null ? "" : escapeHtml(String(state.turnMaxTokens))}">
          </div>
        </div>
        <label for="turn-model">${escapeHtml(t("session.turnModel"))}</label>
        <input id="turn-model" name="turn_model" type="text" placeholder="${escapeHtml(t("session.turnModelPlaceholder"))}" value="${escapeHtml(state.turnModel)}">
        <button type="submit" class="primary-button">${escapeHtml(t("session.optionsSave"))}</button>
      </form>
    </details>
  </div>`;
}

function renderNotesInspector(): string {
  const notes = Array.isArray(state.sessionNotes) ? state.sessionNotes : [];
  const list = state.sessionNotesError
    ? `<div class="vertical-panel-error" role="alert">${escapeHtml(t("notes.loadFailed", { error: state.sessionNotesError }))} <button type="button" class="ghost-button small" data-notes-retry="1">${escapeHtml(t("notes.retry"))}</button></div>`
    : notes.length
      ? notes
          .map((raw: any) => {
            const id = String(raw?.id ?? "");
            const title = String(raw?.title ?? "");
            const body = String(raw?.body ?? "");
            const created = String(raw?.created_at ?? "");
            return `<article class="note-item" data-note-id="${escapeHtml(id)}"><div class="note-item-head"><strong>${escapeHtml(title)}</strong><span class="meta">${escapeHtml(created)}</span><button type="button" class="ghost-button small danger" data-note-delete="${escapeHtml(id)}" aria-label="${escapeHtml(t("notes.deleteAria", { title }))}">${escapeHtml(t("common.delete"))}</button></div>${body ? `<pre class="note-body">${escapeHtml(body)}</pre>` : ""}</article>`;
          })
          .join("")
      : `<div class="empty">${escapeHtml(t("notes.empty"))}</div>`;
  return `<div class="inspector-section" data-notes-section>
    <div class="settings-row"><h3>${escapeHtml(t("notes.title"))}</h3><button type="button" class="ghost-button small" data-note-export="1">${escapeHtml(t("notes.exportTranscript"))}</button></div>
    <form id="note-create-form" class="side-form note-form">
      <label for="note-title">${escapeHtml(t("notes.titleAria"))}</label>
      <input id="note-title" name="title" type="text" maxlength="120" placeholder="${escapeHtml(t("notes.titlePlaceholder"))}" aria-label="${escapeHtml(t("notes.titleAria"))}" autocomplete="off">
      <label for="note-body">${escapeHtml(t("notes.bodyAria"))}</label>
      <textarea id="note-body" name="body" rows="3" placeholder="${escapeHtml(t("notes.bodyPlaceholder"))}" aria-label="${escapeHtml(t("notes.bodyAria"))}"></textarea>
      <button type="submit" class="primary-button">${escapeHtml(t("notes.save"))}</button>
    </form>
    <div class="note-list">${list}</div>
  </div>`;
}

export function syncVerticalInspectorTabs(): void {
  const tabs = document.querySelector<HTMLElement>("#inspector-tabs");
  if (!tabs) return;
  const existing = tabs.querySelector<HTMLButtonElement>("[data-vertical-inspector-tab]");
  const pack = state.activeVertical as any;
  const panels = activeVerticalPanels("inspector");
  const hasSettings = state.verticalSettings.length > 0 || Boolean(state.verticalSettingsError);
  if (!pack?.display_name || (panels.length === 0 && !hasSettings)) {
    existing?.remove();
    return;
  }
  const verticalId = String(pack.id ?? pack.plugin ?? "");
  if (existing && existing.dataset.verticalId === verticalId) {
    existing.textContent = String(pack.display_name);
    return;
  }
  existing?.remove();
  const button = document.createElement("button");
  button.type = "button";
  button.dataset.panel = "vertical";
  button.dataset.verticalInspectorTab = "1";
  button.dataset.verticalId = verticalId;
  button.setAttribute("role", "tab");
  button.setAttribute("aria-controls", "inspector-body");
  button.textContent = String(pack.display_name);
  tabs.insertBefore(button, tabs.querySelector("[data-panel='notes']"));
}

function renderVerticalInspector(): string {
  const pack = state.activeVertical as any;
  const activePack = Boolean(pack && (pack.id || pack.plugin));
  const statusPills = activePack
    ? renderStatusPillsMarkup(state.verticalStatusPills, state.verticalStatusPillsError)
    : "";
  const pillsBlock = statusPills
    ? `<div class="vertical-inspector-status-pills vertical-status-pills">${statusPills}</div>`
    : "";
  const settingsForm = activePack
    ? renderSettingsFormMarkup(pack, state.verticalSettings, state.verticalSettingsError)
    : "";
  const panels = activeVerticalPanels("inspector");
  if (panels.length === 0) {
    const packs = Array.isArray(state.verticalPacks) ? state.verticalPacks : [];
    if (packs.length === 0) {
      return `<div class="inspector-section"><div class="empty">${escapeHtml(t("vertical.noPacks"))}</div></div>`;
    }
    const list = (packs as any[])
      .map((verticalPack) => {
        const modes = (Array.isArray(verticalPack?.modes) ? verticalPack.modes : [])
          .map((mode: any) => escapeHtml(String(mode?.slash_command ?? "")))
          .join(" ");
        return `<div class="vertical-pack-row"><strong>${escapeHtml(String(verticalPack?.display_name ?? ""))}</strong><span class="meta">${escapeHtml(String(verticalPack?.id ?? ""))}</span><span class="meta">${modes}</span></div>`;
      })
      .join("");
    return `<div class="inspector-section vertical-inspector" data-panel-slot="inspector">${pillsBlock}<p class="hint">${escapeHtml(t("vertical.choosePack"))}</p>${list}${settingsForm}</div>`;
  }
  return `<div class="inspector-section vertical-inspector" data-panel-slot="inspector">${pillsBlock}${renderPanelSlot("inspector")}${settingsForm}</div>`;
}

export function renderInspectorView(startSwarmFn: (goal: string) => Promise<void>): void {
  syncVerticalInspectorTabs();
  let activeTabId = "";
  for (const button of document.querySelectorAll<HTMLButtonElement>("#inspector-tabs button")) {
    const active = button.dataset.panel === state.inspector;
    button.classList.toggle("active", active);
    button.setAttribute("aria-selected", String(active));
    button.tabIndex = active ? 0 : -1;
    if (button.dataset.panel) button.id = `inspector-tab-${button.dataset.panel}`;
    if (active) activeTabId = button.id;
  }
  const body = document.querySelector<HTMLElement>("#inspector-body");
  if (!body) return;
  if (activeTabId) body.setAttribute("aria-labelledby", activeTabId);
  const focusedRefresh = document.activeElement instanceof HTMLElement &&
    body.contains(document.activeElement)
    ? document.activeElement.closest<HTMLElement>("[data-vertical-refresh]")?.dataset.verticalRefresh ?? ""
    : "";
  void focusedRefresh;
  if (state.inspector === "swarm") {
    body.innerHTML = renderMissionControl(state);
    return;
  }
  if (state.inspector === "diff") {
    body.innerHTML = renderDiffPanel(state);
    return;
  }
  if (state.inspector === "memory") {
    body.innerHTML = `
      <div class="inspector-section"><h3>${escapeHtml(t("memory.title"))}</h3>
        <form class="side-form" id="memory-search-form"><input id="memory-search" placeholder="${escapeHtml(t("memory.search"))}" /><button class="ghost-button" type="submit">${escapeHtml(t("common.search"))}</button></form>
        <form class="side-form" id="memory-remember-form"><textarea id="memory-content" placeholder="Remember a repository invariant…"></textarea><button class="primary-button" type="submit">${escapeHtml(t("memory.new"))}</button></form>
      </div>
      <div class="inspector-section"><h3>Stored entries (${state.memory.length})</h3>
        ${state.memory.map((item) => `<div class="memory-item"><div class="meta">${escapeHtml(String(item.layer ?? ""))} · ${escapeHtml(String(item.id ?? ""))}</div><div class="content">${escapeHtml(String(item.content ?? ""))}</div></div>`).join("") || `<div class="empty">${escapeHtml(t("memory.empty"))}</div>`}
      </div>`;
    return;
  }
  if (state.inspector === "notes") {
    const existing = body.querySelector<HTMLFormElement>("#note-create-form");
    const draftTitle = existing?.querySelector<HTMLInputElement>("#note-title")?.value ?? "";
    const draftBody = existing?.querySelector<HTMLTextAreaElement>("#note-body")?.value ?? "";
    const active = document.activeElement instanceof HTMLElement && body.contains(document.activeElement)
      ? document.activeElement
      : null;
    const activeId = active?.id ?? "";
    const selectionStart = active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement
      ? active.selectionStart
      : null;
    const selectionEnd = active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement
      ? active.selectionEnd
      : null;
    body.innerHTML = renderNotesInspector();
    if (existing) {
      const titleInput = body.querySelector<HTMLInputElement>("#note-title");
      const bodyInput = body.querySelector<HTMLTextAreaElement>("#note-body");
      if (titleInput) titleInput.value = draftTitle;
      if (bodyInput) bodyInput.value = draftBody;
    }
    if (activeId) {
      const restored = body.querySelector<HTMLElement>(`#${activeId}`);
      restored?.focus();
      if (
        restored instanceof HTMLInputElement ||
        restored instanceof HTMLTextAreaElement
      ) {
        if (selectionStart !== null && selectionEnd !== null) {
          try {
            restored.setSelectionRange(selectionStart, selectionEnd);
          } catch {
            // Some input types do not support selection ranges.
          }
        }
      }
    }
    return;
  }
  if (state.inspector === "vertical") {
    body.innerHTML = renderVerticalInspector();
    if (focusedRefresh) {
      body.querySelector<HTMLElement>(`[data-vertical-refresh="${focusedRefresh}"]`)?.focus();
    }
    return;
  }
  const s = state.sessionSummary;
  body.innerHTML = `<div class="inspector-section"><h3>Session snapshot</h3>
    ${s ? `<dl class="snapshot-list"><dt>Session</dt><dd title="${escapeHtml(String(s.id ?? ""))}">${escapeHtml(workspaceName(state.cwd) || t("nav.sessions"))}</dd><dt>Status</dt><dd>${escapeHtml(String(s.status ?? ""))}</dd><dt>Model</dt><dd><code>${escapeHtml(String(s.model ?? ""))}</code></dd><dt>Events</dt><dd>${escapeHtml(String(s.event_count ?? 0))}</dd></dl>` : `<div class="empty">No active session.</div>`}
  </div>
  ${renderSessionMcpInspector()}
  ${renderSessionOptionsInspector()}`;
  void startSwarmFn;
}

export function addAttachment(path: string): void {
  if (!path || state.attachments.some((a) => a.path === path)) return;
  const image = /\.(png|jpe?g|gif|webp|svg)$/i.test(path);
  state.attachments.push({ name: workspaceName(path), path, kind: image ? "image" : "file" });
}

function imageFailureMessage(reason: string): string {
  if (reason === "too_many") return t("composer.imageTooMany", { count: 4 });
  if (reason === "too_large") return t("composer.imageTooLarge");
  if (reason === "dimensions") return t("composer.imageDimensions", { size: 8192 });
  if (reason === "duplicate") return t("composer.imageDuplicate");
  return t("composer.imageUnreadable");
}

function importPathAttachment(
  path: string,
  onRender: () => void,
  onNotify: (message: string) => void,
): Promise<void> {
  if (!isImagePath(path)) {
    addAttachment(path);
    onRender();
    return Promise.resolve();
  }
  return attachImagePath(path).then((result) => {
    if (result.ok) {
      onRender();
      return;
    }
    onNotify(imageFailureMessage(result.reason));
  });
}

export async function attachFiles(onRender: () => void, onNotify?: (m: string) => void): Promise<void> {
  if (!isTauri()) {
    const chosen = window.prompt("Attach file path:");
    if (chosen) {
      addAttachment(chosen.trim());
      onRender();
    }
    return;
  }
  try {
    const selected = await open({ multiple: true, title: t("composer.attach") });
    const paths = Array.isArray(selected)
      ? selected.map((p) => String(p))
      : typeof selected === "string"
        ? [selected]
        : [];
    if (paths.length > 0) {
      await Promise.all(
        paths.map((path) => importPathAttachment(path, onRender, onNotify ?? (() => {}))),
      );
      onRender();
    }
  } catch (error) {
    onNotify?.(String(error));
  }
}

export async function bindDropTarget(onRender: () => void, onNotify: (m: string) => void): Promise<void> {
  if (!isTauri()) return;
  try {
    await getCurrentWebview().onDragDropEvent((event) => {
      if (event.payload.type === "drop" && event.payload.paths.length > 0) {
        let added = 0;
        const pending = event.payload.paths.map((path) =>
          importPathAttachment(path, onRender, onNotify).then(() => {
            added += 1;
          }),
        );
        void Promise.all(pending).then(() => {
          onRender();
          if (added > 0) onNotify(`${added} attachment(s) added`);
        });
      }
    });
  } catch {
    // Browser harness without webview drag-drop.
  }
}

function wizardIsVisible(): boolean {
  return Boolean(
    document.querySelector(
      "#modal:not([hidden]) .provider-wizard, #modal-nested:not([hidden]) .provider-wizard",
    ),
  );
}

export function openWizardDialog(providerId?: string, step?: number): void {
  const isOpen = wizardIsVisible();
  if (!isOpen) {
    state.providerWizardStep = 1;
    state.providerWizardSelected = "";
    state.providerConnectTest = null;
    state.providerWizardAdvanced = false;
    state.providerCatalogFilter = "";
  }
  if (providerId !== undefined) {
    state.providerWizardSelected = providerId;
    state.providerWizardStep = step ?? 2;
  } else if (step !== undefined) {
    state.providerWizardStep = step;
    if (step === 1) {
      state.providerWizardSelected = "";
      state.providerConnectTest = null;
      state.providerWizardAdvanced = false;
    }
  }
  const html = renderProviderWizardModal(state, state.providerWizardSelected || undefined);
  if (isOpen && refreshModal(html, true)) {
    // fallthrough: still probe local servers on step 1
  } else {
    showModal(html, true);
  }
  if (state.providerWizardStep === 1) {
    const beforeLocal = JSON.stringify(state.providerLocalServers);
    const beforeCatalog = Array.isArray((state as any).providerCatalog)
      ? (state as any).providerCatalog.length
      : 0;
    void Promise.all([loadProviderLocalProbe(), loadProviderCatalog()]).then(() => {
      if (
        wizardIsVisible() &&
        state.providerWizardStep === 1 &&
        (JSON.stringify(state.providerLocalServers) !== beforeLocal ||
          (Array.isArray((state as any).providerCatalog) ? (state as any).providerCatalog.length : 0) !== beforeCatalog)
      ) {
        openWizardDialog(undefined, 1);
      }
    });
  }
}

export function openSettingsHubDialog(): void {
  const wasOpen = state.settingsHubOpen;
  state.settingsHubOpen = true;
  const html = renderSettingsHubModal(state);
  if (wasOpen && refreshModal(html, true)) return;
  showModal(html, true);
}

export function openAutomationsStudioDialog(): void {
  const wasOpen = state.automationsStudioOpen;
  state.automationsStudioOpen = true;
  const html = renderAutomationsStudioModal(state);
  if (wasOpen && refreshModal(html, true)) return;
  showModal(html, true);
}

export function bindModalInteractions(ctx: {
  toast: (m: string) => void;
  applyTheme: () => void;
  renderAll: () => void;
  startSwarm: (g: string) => Promise<void>;
  openWorkspace: (p: string) => Promise<void>;
}): void {
  const card = document.querySelector<HTMLElement>("#modal-card");
  if (!card) return;

  const bindCard = (host: HTMLElement) => {
  host.addEventListener("toggle", (event) => {
    const target = event.target as HTMLElement | null;
    if (target?.matches?.("[data-wizard-advanced]")) {
      state.providerWizardAdvanced = (target as HTMLDetailsElement).open;
    }
  }, true);
  host.addEventListener("click", async (event) => {
    try {
      const target = event.target as HTMLElement;
    if (target.closest("[data-close-modal]") || target.closest("[data-wizard-close]")) {
      closeModal();
      return;
    }
    const mcpTab = target.closest<HTMLElement>("[data-mcp-tab]")?.dataset.mcpTab;
    if (mcpTab) {
      selectMcpTab(target.closest<HTMLFormElement>("form"), mcpTab);
      return;
    }
    const pluginsTab = target.closest<HTMLElement>("[data-plugins-tab]")?.dataset.pluginsTab;
    if (pluginsTab === "plugins" || pluginsTab === "skills") {
      state.pluginsTab = pluginsTab;
      openSettingsHubDialog();
      return;
    }
    const skillToggle = target.closest<HTMLElement>("[data-skill-toggle]");
    if (skillToggle) {
      const name = skillToggle.dataset.skillName ?? "";
      if (name) {
        await apiPost(`/api/v1/skills/${encodeURIComponent(name)}/toggle`, {
          enabled: skillToggle.dataset.enabled !== "1",
          cwd: state.cwd,
        });
        await loadExtensions();
        ctx.toast(t("skills.toggled"));
        openSettingsHubDialog();
      }
      return;
    }
    const localeBtn = target.closest<HTMLElement>("[data-set-locale]")?.dataset.setLocale;
    if (isLocale(localeBtn)) {
      await switchLocale(localeBtn);
      return;
    }
    const actionEl = target.closest<HTMLElement>("[data-action]");
    const action = actionEl?.dataset.action;
    const tabBtn = target.closest<HTMLElement>("[data-settings]")?.dataset.settings;
    if (tabBtn) {
      state.settingsSection = tabBtn as typeof state.settingsSection;
      if (tabBtn === "telemetry") await loadTelemetrySummary();
      if (tabBtn === "about") await fetchSystemInfo();
      if (tabBtn === "plugins" || tabBtn === "skills") await loadExtensions();
      if (tabBtn === "providers") await loadProvidersManage();
      openSettingsHubDialog();
      return;
    }
    if (action === "delete-provider") {
      const pid = actionEl?.dataset.providerId ?? "";
      if (pid) {
        showConfirmModal({
          title: t("wizard.deleteConfirmTitle"),
          message: t("wizard.deleteConfirmMessage", { provider: pid }),
          confirmLabel: t("common.delete"),
          onError: (err) => ctx.toast(String(err)),
          onConfirm: async () => {
            await apiDelete(`/api/v1/providers/${encodeURIComponent(pid)}`);
            await refreshCatalog();
            await loadProvidersManage();
            ctx.renderAll();
            openSettingsHubDialog();
          },
        });
      }
      return;
    }
    if (action === "about-copy-system-info") {
      await fetchSystemInfo();
      const copied = await copySystemInfo();
      ctx.toast(copied ? t("settings.aboutCopied") : t("settings.aboutCopyFailed"));
      openSettingsHubDialog();
      return;
    }
    if (action === "about-release-notes") {
      await fetchUpdateStatus(false);
      openReleaseNotesModal(state.updateStatus ?? undefined);
      return;
    }
    if (action === "about-report-bug") {
      await fetchSystemInfo();
      try {
        const res = await apiPost<Json>("/api/v1/telemetry/bug-report", {
          title: `Bug report: fcode v${String((state.systemInfo as any)?.version ?? state.version).replace(/^v/i, "")}`,
          notes: systemInfoMarkdown(),
        });
        const githubUrl = String(res.github_url ?? "");
        if (githubUrl) {
          await openExternalUrl(githubUrl);
          ctx.toast(t("settings.aboutReportOpened"));
        } else {
          ctx.toast(t("settings.aboutReportFailed"));
        }
      } catch {
        ctx.toast(t("settings.aboutReportFailed"));
      }
      return;
    }
    if (action === "about-check-updates") {
      await fetchUpdateStatus(true);
      openUpdaterModalDialog();
      return;
    }
    if (target.closest("[data-update-notes]")) {
      await fetchUpdateStatus(false);
      openReleaseNotesModal(state.updateStatus ?? undefined);
      return;
    }
    const wizardPreset = target.closest<HTMLElement>("[data-wizard-preset]")?.dataset.wizardPreset;
    if (wizardPreset) {
      state.providerWizardAdvanced = false;
      openWizardDialog(wizardPreset);
      return;
    }
    if (target.closest("[data-update-check]")) {
      await fetchUpdateStatus(true);
      openSettingsHubDialog();
      return;
    }
    if (target.closest("[data-update-apply]")) {
      await applyUpdate();
      openSettingsHubDialog();
      return;
    }
    if (target.closest("[data-update-restart]")) {
      await restartToUpdate();
      openSettingsHubDialog();
      return;
    }
    if (action === "open-raw-config") {
      const kind = actionEl?.dataset.configKind ?? "mcp";
      await openRawConfigModal(kind, ctx.toast);
      return;
    }
    if (action === "open-config-folder") {
      const kind = actionEl?.dataset.configKind ?? "mcp";
      const scope = actionEl?.dataset.configScope ?? "global";
      const targetKind = kind === "mcp"
        ? "mcp_folder"
        : kind === "skills"
          ? (scope === "workspace" ? "skills_workspace" : "skills_global")
          : kind === "plugins"
            ? (scope === "workspace" ? "plugins_workspace" : "plugins_global")
            : kind;
      await openConfigTarget(targetKind, ctx.toast, { cwd: state.cwd });
      return;
    }
    if (action === "open-provider-wizard") {
      const providerId = actionEl?.dataset.providerId
        || target.closest<HTMLElement>("[data-provider-id]")?.dataset.providerId;
      await loadProvidersManage();
      openWizardDialog(providerId);
      return;
    }
    if (action === "set-default-model") {
      const model = actionEl?.dataset.model
        || target.closest<HTMLElement>("[data-model]")?.dataset.model;
      if (model) {
        await switchModel(model);
        ctx.renderAll();
        if (state.settingsHubOpen) openSettingsHubDialog();
        else if (state.automationsStudioOpen) openAutomationsStudioDialog();
      }
      return;
    }
    if (action === "open-automations" || action === "open-automations-studio") {
      await refreshSchedules();
      openAutomationsStudioDialog();
      return;
    }
    if (action === "close-automations-studio") {
      closeModal();
      return;
    }
    if (action === "open-importer-modal") {
      closeModal();
      openImporterModal((msg) => {
        ctx.toast(msg);
        void refreshCatalog().then(() => ctx.renderAll());
      });
      return;
    }
    if (action === "open-updater-modal") {
      closeModal();
      openUpdaterModal(
        () => fetchUpdateStatus(true),
        () => applyUpdate(),
      );
      return;
    }
    if (action === "telemetry-bug-report") {
      const res = await apiPost<Json>("/api/v1/telemetry/bug-report", {});
      const markdown = String(res.markdown ?? "");
      if (markdown) {
        try {
          await navigator.clipboard?.writeText(markdown);
          ctx.toast(t("telemetry.issueCopied"));
        } catch {
          // Clipboard may be unavailable in headless or permission-restricted contexts.
        }
      }
      const githubUrl = String(res.github_url ?? "");
      const preview = markdown.length > 4000 ? `${markdown.slice(0, 4000)}\n…` : markdown;
      showModal(`<h2>Bug report preview</h2>
        <p>Secrets and absolute paths are scrubbed before anything is shared.</p>
        <pre class="bug-report-preview" data-markdown="${escapeHtml(markdown)}">${escapeHtml(preview || "No bug report body was returned.")}</pre>
        <div class="modal-actions">
          ${githubUrl ? `<a class="primary-button" href="${escapeHtml(githubUrl)}" target="_blank" rel="noopener noreferrer">Open GitHub Issue</a>` : ""}
          <button type="button" class="ghost-button" data-action="bug-report-copy">${escapeHtml(t("toast.copied"))}</button>
          <button type="button" class="primary-button" data-close-modal="1">${escapeHtml(t("common.close"))}</button>
        </div>`);
      return;
    }
    if (action === "bug-report-copy") {
      const markdown = host.querySelector<HTMLElement>("pre.bug-report-preview")?.dataset.markdown ?? "";
      if (markdown) {
        try {
          await navigator.clipboard?.writeText(markdown);
          ctx.toast(t("telemetry.issueCopied"));
        } catch {
          ctx.toast("clipboard unavailable");
        }
      }
      return;
    }
    if (action === "toggle-mascot-animation") {
      state.formal = !state.formal;
      localStorage.setItem("fcode-formal", state.formal ? "1" : "0");
      ctx.applyTheme();
      await patchSettings({ formal_mascot: state.formal });
      openSettingsHubDialog();
      return;
    }
    if (await handleSharedShellAction(action, actionEl, target, card, { toast: ctx.toast, onAfterChange: () => {} })) {
      return;
    }
    const pluginAction = target.closest<HTMLElement>("[data-plugin-toggle], [data-plugin-reload], [data-plugin-execute], [data-plugin-delete]");
    if (pluginAction) {
      const pname = pluginAction.dataset.pluginName ?? "";
      if (!pname) return;
      if (pluginAction.hasAttribute("data-plugin-toggle")) {
        const enable = pluginAction.dataset.enabled !== "1";
        await apiPost(`/api/v1/plugins/${encodeURIComponent(pname)}/${enable ? "enable" : "disable"}`, {});
      } else if (pluginAction.hasAttribute("data-plugin-reload")) {
        await apiPost(`/api/v1/plugins/${encodeURIComponent(pname)}/reload`, {});
      } else if (pluginAction.hasAttribute("data-plugin-execute")) {
        const pluginRow = (state.pluginsRuntime?.snapshot?.plugins as Json[] | undefined)?.find((p) => p.name === pname);
        const cmd = Array.isArray(pluginRow?.commands) && pluginRow.commands[0] ? String(pluginRow.commands[0]) : pname;
        const res = await apiPost<Json>(`/api/v1/plugins/${encodeURIComponent(pname)}/execute`, { command: cmd, cwd: state.cwd, args: [] });
        ctx.toast(String(res.output ?? `Executed ${pname}`));
      } else if (pluginAction.hasAttribute("data-plugin-delete")) {
        showConfirmModal({
          title: t("common.delete"),
          message: `Delete plugin "${pname}"?`,
          confirmLabel: t("common.delete"),
          onError: (err) => ctx.toast(String(err)),
          onConfirm: async () => {
            await apiDelete(`/api/v1/plugins/${encodeURIComponent(pname)}`);
            await loadExtensions();
            openSettingsHubDialog();
          },
        });
        return;
      }
      await loadExtensions();
      openSettingsHubDialog();
      return;
    }
    const wizardBack = target.closest<HTMLElement>("[data-wizard-back]");
    if (wizardBack) {
      openWizardDialog(undefined, 1);
      return;
    }
    const wizardCustom = target.closest<HTMLElement>("[data-wizard-custom]");
    if (wizardCustom) {
      state.providerWizardAdvanced = true;
      openWizardDialog("custom", 2);
      return;
    }
    const connectBtn = target.closest<HTMLElement>("[data-wizard-connect]");
    if (connectBtn) {
      if (connectBtn.getAttribute("aria-busy") === "true") return;
      const pid = connectBtn.dataset.providerId
        || connectBtn.closest<HTMLElement>(".provider-wizard")?.dataset.providerId
        || state.providerWizardSelected;
      if (!pid) return;
      connectBtn.setAttribute("aria-busy", "true");
      if (connectBtn instanceof HTMLButtonElement) connectBtn.disabled = true;
      const apiKey = (
        host.querySelector<HTMLInputElement>("[data-wizard-connect-key]")?.value
        || host.querySelector<HTMLInputElement>("[data-wizard-new-key-secret]")?.value
        || ""
      ).trim();
      const details = host.querySelector<HTMLDetailsElement>("[data-wizard-advanced]");
      if (details) state.providerWizardAdvanced = details.open;
      const baseUrl = host.querySelector<HTMLInputElement>("[data-wizard-base-url]")?.value.trim() ?? "";
      const wire = host.querySelector<HTMLSelectElement>("[data-wizard-wire]")?.value.trim() ?? "";
      const apiKeyEnv = host.querySelector<HTMLInputElement>("[data-wizard-api-key-env]")?.value.trim() ?? "";
      const models = (host.querySelector<HTMLInputElement>("[data-wizard-models]")?.value ?? "")
        .split(",")
        .map((model) => model.trim())
        .filter(Boolean);
      const body: Record<string, unknown> = { id: pid, test: true };
      if (apiKey) body.api_key = apiKey;
      if (baseUrl) body.base_url = baseUrl;
      if (wire) body.wire = wire;
      if (apiKeyEnv) body.api_key_env = apiKeyEnv;
      if (models.length > 0) body.chat_models = models;
      let res: Json;
      try {
        res = await apiPost<Json>("/api/v1/providers/connect", body);
      } catch (error) {
        state.providerConnectTest = {
          ok: false,
          skipped: false,
          status: null,
          latency_ms: 0,
          models_count: 0,
          error: String(error),
          requestError: true,
        };
        state.providerWizardSelected = pid;
        state.providerWizardStep = 2;
        if (wizardIsVisible()) openWizardDialog(pid, 2);
        ctx.toast(String(error));
        return;
      }
      state.providerConnectTest = (res.test ?? null) as Json | null;
      state.providerWizardSelected = pid;
      state.providerWizardStep = 2;
      await refreshCatalog();
      await loadProvidersManage();
      if (wizardIsVisible()) openWizardDialog(pid, 2);
      ctx.toast(
        res.test?.ok
          ? t("wizard.toastConnected", { provider: pid })
          : t("wizard.toastConnectFailed", { provider: pid }),
      );
      return;
    }
    if (target.closest("[data-wizard-add-key]")) {
      const pid = target.closest<HTMLElement>("[data-wizard-add-key]")?.dataset.providerId || host.querySelector<HTMLInputElement>("[data-wizard-provider-name]")?.value.trim() || "custom";
      const name = host.querySelector<HTMLInputElement>("[data-wizard-new-key-name]")?.value.trim() || "key";
      const secret = host.querySelector<HTMLInputElement>("[data-wizard-new-key-secret]")?.value.trim() || "";
      const priority = Number(host.querySelector<HTMLInputElement>("[data-wizard-new-key-priority]")?.value ?? 1);
      const weight = Number(host.querySelector<HTMLInputElement>("[data-wizard-new-key-weight]")?.value ?? 1);
      if (!secret) { ctx.toast(t("wizard.enterKey")); return; }
      await apiPost(`/api/v1/providers/${encodeURIComponent(pid)}/keys`, { name, api_key: secret, priority, weight, enabled: true });
      await loadProvidersManage();
      openWizardDialog(pid);
      return;
    }
    const toggleKeyBtn = target.closest<HTMLElement>("[data-wizard-toggle-key]");
    if (toggleKeyBtn) {
      const pid = toggleKeyBtn.dataset.providerId ?? "";
      const kid = toggleKeyBtn.dataset.keyId ?? "";
      if (!pid || !kid) return;
      const enabled = toggleKeyBtn.dataset.keyEnabled === "1";
      await apiPatch(`/api/v1/providers/${encodeURIComponent(pid)}/keys/${encodeURIComponent(kid)}`, { enabled: !enabled });
      await loadProvidersManage();
      if (wizardIsVisible()) openWizardDialog(pid, 2);
      return;
    }
    const testKeyBtn = target.closest<HTMLElement>("[data-wizard-test-key]");
    if (testKeyBtn) {
      const pid = testKeyBtn.dataset.providerId ?? "";
      const kid = testKeyBtn.dataset.keyId ?? "";
      const res = await apiPost<Json>(`/api/v1/providers/${encodeURIComponent(pid)}/keys/${encodeURIComponent(kid)}/test`, {});
      ctx.toast(`${pid}/${kid}: ${res.status ?? "tested"} (${res.latency_ms ?? 0}ms)`);
      return;
    }
    const delKeyBtn = target.closest<HTMLElement>("[data-wizard-delete-key]");
    if (delKeyBtn) {
      const pid = delKeyBtn.dataset.providerId ?? "";
      const kid = delKeyBtn.dataset.keyId ?? "";
      showConfirmModal({
        title: t("common.delete"),
        message: `Remove key "${kid}" from ${pid}?`,
        confirmLabel: t("common.delete"),
        onError: (err) => ctx.toast(String(err)),
        onConfirm: async () => {
          await apiDelete(`/api/v1/providers/${encodeURIComponent(pid)}/keys/${encodeURIComponent(kid)}`);
          await loadProvidersManage();
          openWizardDialog(pid);
        },
      });
      return;
    }
    if (target.closest("[data-wizard-discover]")) {
      const pid = host.querySelector<HTMLInputElement>("[data-wizard-provider-name]")?.value.trim() || host.querySelector<HTMLElement>(".provider-wizard")?.dataset.providerId || "";
      const base_url = host.querySelector<HTMLInputElement>("[data-wizard-base-url]")?.value.trim() || undefined;
      const api_key = (
        host.querySelector<HTMLInputElement>("[data-wizard-new-key-secret]")?.value
        || host.querySelector<HTMLInputElement>("[data-wizard-connect-key]")?.value
        || ""
      ).trim() || undefined;
      const res = await apiPost<Json>(`/api/v1/providers/${encodeURIComponent(pid)}/discover`, { base_url, api_key });
      const discovered = Array.isArray(res.models) ? res.models.map(String) : [];
      const modelsInput = host.querySelector<HTMLInputElement>("[data-wizard-models]");
      if (modelsInput && discovered.length > 0) modelsInput.value = discovered.join(", ");
      ctx.toast(t("wizard.discovered", { count: discovered.length }));
      return;
    }
    if (target.closest("[data-wizard-save]")) {
      const pid = host.querySelector<HTMLInputElement>("[data-wizard-provider-name]")?.value.trim() || "custom";
      const base_url = host.querySelector<HTMLInputElement>("[data-wizard-base-url]")?.value.trim() || "";
      const wire = host.querySelector<HTMLSelectElement>("[data-wizard-wire]")?.value || "openai_chat";
      const api_key_env = host.querySelector<HTMLInputElement>("[data-wizard-api-key-env]")?.value.trim() || null;
      const chat_models = (host.querySelector<HTMLInputElement>("[data-wizard-models]")?.value ?? "")
        .split(",")
        .map((m) => m.trim())
        .filter(Boolean);
      const rotation = host.querySelector<HTMLSelectElement>("[data-wizard-rotation]")?.value || "round_robin";
      const cooldown_base_secs = Number(host.querySelector<HTMLInputElement>("[data-wizard-cooldown]")?.value ?? 60);
      const scopeVal = host.querySelector<HTMLInputElement>("[data-wizard-scope]:checked")?.value;
      const newSecret = (
        host.querySelector<HTMLInputElement>("[data-wizard-new-key-secret]")?.value
        || host.querySelector<HTMLInputElement>("[data-wizard-connect-key]")?.value
        || ""
      ).trim();
      const newKeyName = host.querySelector<HTMLInputElement>("[data-wizard-new-key-name]")?.value.trim() || "primary";
      const newPriority = Number(host.querySelector<HTMLInputElement>("[data-wizard-new-key-priority]")?.value ?? 1);
      const newWeight = Number(host.querySelector<HTMLInputElement>("[data-wizard-new-key-weight]")?.value ?? 1);
      await apiPost("/api/v1/providers/manage", {
        id: pid,
        base_url,
        wire,
        api_key_env,
        chat_models,
        rotation,
        cooldown_base_secs,
        workspace_cwd: scopeVal === "workspace" ? state.cwd : null,
        keys: newSecret ? [{ id: "key-1", name: newKeyName, api_key: newSecret, enabled: true, priority: newPriority, weight: newWeight }] : undefined,
      });
      await refreshCatalog();
      if (chat_models.length > 0) {
        const savedRoute = `${pid}/${chat_models[0]}`;
        state.model = savedRoute;
        await patchSettings({ default_model: savedRoute });
      }
      await loadProvidersManage();
      closeModal();
      ctx.renderAll();
      ctx.toast(t("toast.saved", { name: pid }));
    }
    } catch (error) {
      ctx.toast(String(error));
    }
  });
  };

  const bindCardSubmit = (host: HTMLElement) => host.addEventListener("submit", async (event) => {
    const form = event.target as HTMLFormElement;
    try {
      if (
        form.id.startsWith("automation-studio-nl-form") ||
        form.id === "plugin-create-form" ||
        form.id === "skill-create-form" ||
        form.id === "telemetry-otlp-form" ||
        form.id === "mcp-form"
      ) {
        event.preventDefault();
        await handleSharedFormSubmit(form, {
          toast: ctx.toast,
          onAfterChange: () => {
            if (state.settingsHubOpen) openSettingsHubDialog();
            else if (state.automationsStudioOpen) openAutomationsStudioDialog();
          },
        });
      }
    } catch (error) {
      ctx.toast(String(error));
    }
  });

  const bindCardChange = (host: HTMLElement) => host.addEventListener("change", async (event) => {
    const target = event.target as HTMLElement;
    try {
      if (target.matches("[data-setting='theme']")) {
        const val = (target as HTMLSelectElement).value;
        if (!THEME_OPTIONS.some((option) => option.id === val)) return;
        state.theme = val as ThemeId;
        ctx.applyTheme();
        await patchSettings({ theme: state.theme });
      } else if (target.matches("[data-setting='diagnostics_enabled']")) {
        const checked = (target as HTMLInputElement).checked;
        state.diagnosticsEnabled = checked;
        await updateDiagnostics(checked);
      } else if (target.matches("[data-setting='crash_reports_enabled']")) {
        const checked = (target as HTMLInputElement).checked;
        const previous = state.crashReportsEnabled;
        state.crashReportsEnabled = checked;
        const saved = await patchSettings({ crash_reports_enabled: checked });
        if (!saved) {
          state.crashReportsEnabled = previous;
          ctx.toast(t("error.saveFailed", { name: t("settings.section.privacy") }));
        } else {
          ctx.toast(t("toast.settingsSaved"));
        }
        openSettingsHubDialog();
      } else if (target.matches("[data-update-channel]")) {
        const raw = (target as HTMLSelectElement).value;
        const value = raw === "preview" || raw === "rc" ? raw : "stable";
        state.updateChannel = value;
        await patchSettings({ update_channel: value });
        await fetchUpdateStatus(true);
        openSettingsHubDialog();
      } else if (target.matches("[data-update-auto-download]")) {
        const checked = (target as HTMLInputElement).checked;
        state.updateAutoDownload = checked;
        await patchSettings({ update_auto_download_enabled: checked });
        await fetchUpdateStatus(true);
        openSettingsHubDialog();
      } else if (target.matches("[data-setting='max_agent_steps']")) {
        const parsed = Number.parseInt((target as HTMLInputElement).value, 10);
        const value = Number.isFinite(parsed) ? Math.max(4, Math.min(512, parsed)) : 64;
        state.maxAgentSteps = value;
        const saved = await patchSettings({ max_agent_steps: value });
        if (saved) ctx.toast(t("toast.settingsSaved"));
        ctx.renderAll();
        if (state.settingsHubOpen) openSettingsHubDialog();
      } else if (target.matches("[data-setting='swarm_auto_routing']")) {
        const checked = (target as HTMLInputElement).checked;
        state.orchestratorMode = checked ? "auto" : "manual";
        localStorage.setItem("fcode-orchestrator", state.orchestratorMode);
        await patchSettings({ swarm_auto_routing: checked });
        ctx.renderAll();
        if (state.settingsHubOpen) openSettingsHubDialog();
      } else if (target.matches("[data-models-ready-only]")) {
        state.modelCatalogReadyOnly = (target as HTMLInputElement).checked;
        ctx.renderAll();
        if (state.settingsHubOpen) openSettingsHubDialog();
      } else if (target.closest("[data-role-select]")) {
        const roleSel = target.closest<HTMLSelectElement>("[data-role-select]");
        const role = roleSel?.dataset.roleSelect;
        if (role) {
          state.swarmRoleOverrides = { ...state.swarmRoleOverrides, [role]: roleSel.value };
          await patchSettings({ swarm_role_overrides: state.swarmRoleOverrides });
          ctx.renderAll();
          if (state.settingsHubOpen) openSettingsHubDialog();
        }
      } else if (target.matches("#mcp-auth-mode, [data-mcp-auth-mode]")) {
        applyMcpAuthVisibility(target.closest<HTMLFormElement>("form"));
      }
    } catch (error) {
      ctx.toast(String(error));
    }
  });

  const bindCardInput = (host: HTMLElement) => host.addEventListener("input", (event) => {
    const target = event.target as HTMLElement;
    if (target.matches("[data-models-search]")) {
      const active = target as HTMLInputElement;
      state.modelCatalogFilter = active.value;
      const selStart = active.selectionStart;
      const selEnd = active.selectionEnd;
      if (state.settingsHubOpen) openSettingsHubDialog();
      else if (state.automationsStudioOpen) openAutomationsStudioDialog();
      const cardNow = activeModalCard() ?? host;
      const next = cardNow.querySelector<HTMLInputElement>("[data-models-search]");
      if (next) {
        next.focus({ preventScroll: true });
        try { if (selStart !== null && selEnd !== null) next.setSelectionRange(selStart, selEnd); } catch { /* ignore */ }
      }
      return;
    }
    if (target.matches("[data-provider-catalog-search]")) {
      state.providerCatalogFilter = (target as HTMLInputElement).value;
      const active = target as HTMLInputElement;
      const selStart = active.selectionStart;
      const selEnd = active.selectionEnd;
      const wizard = host.querySelector<HTMLElement>(".provider-wizard");
      if (wizard) {
        const providerId = wizard.dataset.providerId;
        const draft = [
          "[data-wizard-provider-name]",
          "[data-wizard-base-url]",
          "[data-wizard-wire]",
          "[data-wizard-api-key-env]",
          "[data-wizard-models]",
          "[data-wizard-rotation]",
          "[data-wizard-cooldown]",
        ].map((sel) => [sel, wizard.querySelector<HTMLInputElement | HTMLSelectElement>(sel)?.value] as const);
        host.innerHTML = renderProviderWizardModal(state, providerId);
        host.querySelectorAll<HTMLElement>("[data-close-modal]").forEach((btn) => btn.addEventListener("click", closeModal));
        for (const [sel, val] of draft) {
          if (val === undefined) continue;
          const el = host.querySelector<HTMLInputElement | HTMLSelectElement>(sel);
          if (el) el.value = val;
        }
        const next = host.querySelector<HTMLInputElement>("[data-provider-catalog-search]");
        if (next) {
          next.focus({ preventScroll: true });
          try { if (selStart !== null && selEnd !== null) next.setSelectionRange(selStart, selEnd); } catch { /* ignore */ }
        }
      }
    }
  });

  bindCard(card);
  bindCardSubmit(card);
  bindCardChange(card);
  bindCardInput(card);

  ensureNestedModal();
  const nested = document.querySelector<HTMLElement>("#modal-nested-card");
  if (nested) {
    bindCard(nested);
    bindCardSubmit(nested);
    bindCardChange(nested);
    bindCardInput(nested);
  }
}
