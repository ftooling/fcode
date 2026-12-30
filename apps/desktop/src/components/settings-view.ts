// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { getLocale, t } from "../i18n";
import { escapeHtml } from "../lib/format";
import { THEME_OPTIONS } from "../lib/themes";
import type { McpServer, SettingsSection, UiState } from "../state/types";
import { renderBrandMarkMarkup, renderWordmarkMarkup, WORDMARK } from "./brand-lockup";
import { renderPluginsSection, renderSkillsSection } from "./plugins-view";
import { renderAutomationsPage } from "./automations";
import { renderTelemetryDashboardMarkup } from "./telemetry-dashboard";
import { renderUpdaterSection } from "./updater-modal";
import { providerDisplayMetaById, providerHint } from "./provider-wizard";

const MIN = "";

/** Updater callbacks are owned by the shell wiring; the panel renders markup only. */
const NOOP_UPDATE_ACTION = async (): Promise<void> => {};

const TABS = [
  "general",
  "appearance",
  "providers",
  "models",
  "mcp",
  "plugins",
  "skills",
  "connectors",
  "automations",
  "telemetry",
  "updates",
  "shortcuts",
  "about",
] as const;

const HUB_NAV = [
  "general",
  "appearance",
  "providers",
  "models",
  "mcp",
  "plugins",
  "skills",
  "connectors",
  "automations",
  "telemetry",
  "updates",
  "shortcuts",
  "about",
] as const;

const MCP_PRESETS = [
  "fcode-filesystem",
  "fcode-git",
  "fcode-memory",
  "fcode-web",
  "fcode-diagnostics",
  "fcode-docs",
] as const;

const ROLE_KEYS = ["planner", "coder", "reviewer", "fast"] as const;

function tabLabel(key: string): string {
  if (key === "updates") return t("updater.title");
  return t(`settings.tab.${key}`);
}

/** Distinct labels for Settings sections that also exist as top-level views. */
function hubNavLabel(key: string): string {
  const distinct: Record<string, string> = {
    models: t("settings.hubNav.models"),
    mcp: t("settings.hubNav.mcp"),
    plugins: t("settings.hubNav.plugins"),
    automations: t("settings.hubNav.automations"),
    telemetry: t("settings.privacyTitle"),
  };
  return distinct[key] ?? tabLabel(key);
}

function asArray(value: unknown): any[] {
  return Array.isArray(value) ? value : [];
}

function modelRoute(item: any): string {
  const direct = String(item?.route ?? "").trim();
  if (direct) return direct;
  const provider = String(item?.provider ?? item?.provider_id ?? item?.source ?? "").trim();
  const id = String(item?.id ?? item?.model ?? item?.name ?? "").trim();
  if (provider && id) return `${provider}/${id}`;
  return id || provider;
}

function modelProviderId(item: any, route: string): string {
  return String(
    item?.provider ?? item?.provider_id ?? item?.source ?? route.split("/")[0] ?? "",
  ).trim();
}

function modelLabel(item: any, route: string, provider: string): string {
  const raw = String(item?.label ?? item?.display_name ?? item?.name ?? item?.model ?? "").trim();
  if (raw && raw !== route && raw.toLowerCase() !== provider.toLowerCase()) return raw;
  const prefix = provider ? `${provider}/` : "";
  const stripped = prefix && route.startsWith(prefix) ? route.slice(prefix.length) : route;
  const modelId = String(item?.model ?? "").trim();
  return modelId || stripped || route;
}

function providerDisplayName(state: UiState, providerId: string): string {
  if (!providerId) return t("models.unknownProvider");
  const s = state as any;
  const pools = [...asArray(s.providers), ...asArray(s.providerManage), ...asArray(s.providerCatalog)];
  const found = pools.find((entry) => {
    const id = String(entry?.id ?? "").trim();
    const name = String(entry?.name ?? "").trim();
    return id === providerId || name.toLowerCase() === providerId.toLowerCase();
  });
  if (found) {
    const name = String(found.name ?? found.id ?? providerId).trim();
    if (name) return name;
  }
  return providerId;
}

function modelContext(item: any): string {
  const ctx = item?.context_window ?? item?.contextWindow ?? item?.context ?? item?.context_length;
  if (typeof ctx === "number" && Number.isFinite(ctx)) {
    return t("models.context", { size: `${Math.round(ctx / 1024)}K` });
  }
  if (typeof ctx === "string" && ctx.trim()) return ctx;
  return "";
}

function modelCapabilities(item: any): string[] {
  const out: string[] = [];
  const add = (raw: string) => {
    const value = raw.trim().toLowerCase();
    if (!value || ["chat", "completion", "default", "text"].includes(value)) return;
    if (["vision", "image", "images", "multimodal"].includes(value)) out.push(t("models.capability.vision"));
    else if (["tools", "tool", "tool_use", "tool_call", "tools_call", "function_calling"].includes(value)) out.push(t("models.capability.tools"));
    else if (["reasoning", "thinking", "thought"].includes(value)) out.push(t("models.capability.reasoning"));
  };
  for (const cap of asArray(item?.capabilities ?? item?.tags ?? item?.modes)) add(String(cap));
  if (item?.reasoning) add("reasoning");
  if (item?.vision) add("vision");
  if (item?.tool_use || item?.tools) add("tools");
  return [...new Set(out)].slice(0, 4);
}

function isModelReady(item: any): boolean {
  if (typeof item?.ready === "boolean") return item.ready;
  if (typeof item?.enabled === "boolean") return item.enabled;
  if (typeof item?.status === "string") return item.status === "ready" || item.status === "active";
  return true;
}

interface ModelOption {
  route: string;
  label: string;
  provider: string;
  providerName: string;
  ready: boolean;
  capabilities: string[];
  context: string;
  raw: any;
}

function collectModelOptions(state: UiState): ModelOption[] {
  const s = state as any;
  const rawModels = [...asArray(s.models), ...asArray(s.modelProfiles)];
  const seen = new Set<string>();
  const out: ModelOption[] = [];
  for (const item of rawModels) {
    const route = modelRoute(item);
    if (!route || seen.has(route)) continue;
    seen.add(route);
    const provider = modelProviderId(item, route);
    out.push({
      route,
      label: modelLabel(item, route, provider),
      provider,
      providerName: providerDisplayName(state, provider),
      ready: isModelReady(item),
      capabilities: modelCapabilities(item),
      context: modelContext(item),
      raw: item,
    });
  }
  // Include configured provider chat models as fallback.
  for (const provider of asArray(s.providers)) {
    const pid = String(provider?.id ?? provider?.name ?? "").trim();
    for (const m of asArray(provider?.chat_models ?? provider?.models)) {
      const rawId = String(m ?? "").trim();
      if (!rawId) continue;
      const route = rawId.includes("/") ? rawId : (pid ? `${pid}/${rawId}` : rawId);
      if (seen.has(route)) continue;
      seen.add(route);
      out.push({
        route,
        label: modelLabel(typeof m === "string" ? { id: rawId } : m, route, pid),
        provider: pid || route.split("/")[0] || "",
        providerName: providerDisplayName(state, pid || route.split("/")[0] || ""),
        ready: Boolean(provider?.ready ?? false),
        capabilities: modelCapabilities(typeof m === "object" ? m : {}),
        context: modelContext(typeof m === "object" ? m : {}),
        raw: { id: rawId, provider: pid },
      });
    }
  }
  return out;
}

function renderMcpSection(state: UiState): string {
  const servers: McpServer[] = Array.isArray(state.mcp) ? state.mcp : [];
  return `<div class="settings-section mcp-section">
    <div class="settings-row mcp-page-header">
      <div>
        <div class="section-title"><span>${escapeHtml(t("settings.mcpPresets"))}</span></div>
        <p class="hint">${escapeHtml(t("mcp.subtitle"))}</p>
      </div>
      <div class="row-actions">
        <button type="button" class="ghost-button" data-action="open-config-folder" data-config-kind="mcp" ${MIN}>${escapeHtml(t("mcp.openConfigFolder"))}</button>
        <button type="button" class="ghost-button" data-action="open-raw-config" data-config-kind="mcp" ${MIN}>${escapeHtml(t("mcp.openRawConfig"))}</button>
        <button type="button" class="primary-button" data-action="toggle-mcp-add" ${MIN}>${escapeHtml(t("mcp.addServer"))}</button>
      </div>
    </div>
    <div class="preset-grid">
      ${MCP_PRESETS.map(
        (preset) =>
          `<button type="button" class="preset-card" data-mcp-preset="${preset}" ${MIN}><b>${escapeHtml(preset)}</b><span>${escapeHtml(preset.replace(/^fcode-/, ""))}</span></button>`,
      ).join("")}
    </div>
    <div class="section-title"><span>${escapeHtml(t("cordis.mcp"))}</span><span class="hint">${servers.length}</span></div>
    <div class="mcp-server-list">
      ${servers
        .map((server, index) => {
          const s = server as any;
          const name = String(server?.name ?? `server-${index}`);
          const transport = String(s?.transport ?? (s?.url ? "streamable_http" : "stdio"));
          const enabled = s?.enabled !== false && s?.status !== "disabled";
          const ready = enabled && ["ready", "connected", undefined].includes(s?.status as string | undefined);
          const statusLabel = enabled ? (ready ? t("status.ready") : t("status.offline")) : t("automation.disabled");
          const hasAuth = Boolean(s?.has_auth ?? s?.auth ?? s?.bearer_token ?? s?.headers);
          const meta = transport === "stdio"
            ? `${escapeHtml(server.scope ?? "global")} · ${escapeHtml(String(server.command ?? ""))}`
            : `${escapeHtml(server.scope ?? "global")} · ${escapeHtml(String(s?.url ?? ""))}`;
          return `<div class="side-item mcp-server-card" data-mcp-name="${escapeHtml(name)}">
            <span class="row">
              <span class="name"><span class="status-dot ${ready ? "ready" : "muted"}" aria-hidden="true"></span>${escapeHtml(name)}</span>
              <span class="row-actions">
                <span class="badge transport-badge">${escapeHtml(transport)}</span>
                ${hasAuth ? `<span class="badge auth-badge">${escapeHtml(t("mcp.authBadge"))}</span>` : ""}
                <span class="badge ${ready ? "ready" : ""}">${escapeHtml(statusLabel)}</span>
                <button type="button" class="ghost-button small" data-action="mcp-toggle" data-id="${escapeHtml(name)}" data-enabled="${enabled ? "1" : "0"}" ${MIN}>${escapeHtml(enabled ? t("common.disable") : t("common.enable"))}</button>
                <button type="button" class="ghost-button small danger" data-action="mcp-remove" data-id="${escapeHtml(name)}" ${MIN}>${escapeHtml(t("common.remove"))}</button>
              </span>
            </span>
            <span class="meta">${meta}</span>
          </div>`;
        })
        .join("") || `<div class="empty">${escapeHtml(t("mcp.empty"))}</div>`}
    </div>
    <form id="mcp-form" class="side-form mcp-add-form">
      <div class="section-title"><span>${escapeHtml(t("mcp.addServer"))}</span></div>
      <div class="mcp-tabs" role="tablist" aria-label="${escapeHtml(t("mcp.transportLabel"))}">
        <button type="button" class="mcp-tab active" role="tab" aria-selected="true" data-mcp-tab="stdio">${escapeHtml(t("mcp.localTab"))}</button>
        <button type="button" class="mcp-tab" role="tab" aria-selected="false" data-mcp-tab="remote">${escapeHtml(t("mcp.remoteTab"))}</button>
      </div>
      <input type="hidden" name="transport" value="stdio" data-mcp-transport>
      <label for="mcp-name">${escapeHtml(t("mcp.nameLabel"))}</label>
      <input id="mcp-name" type="text" name="name" placeholder="${escapeHtml(t("settings.mcpNamePlaceholder"))}" ${MIN}>
      <div class="mcp-transport-fields" data-mcp-fields="stdio">
        <label for="mcp-command">${escapeHtml(t("mcp.commandLabel"))}</label>
        <input id="mcp-command" type="text" name="command" placeholder="${escapeHtml(t("settings.mcpCommandPlaceholder"))}" ${MIN}>
        <label for="mcp-args">${escapeHtml(t("mcp.argsLabel"))}</label>
        <input id="mcp-args" type="text" name="args" placeholder="${escapeHtml(t("mcp.argsPlaceholder"))}" ${MIN}>
      </div>
      <div class="mcp-transport-fields" data-mcp-fields="remote" hidden>
        <label for="mcp-url">${escapeHtml(t("mcp.urlLabel"))}</label>
        <input id="mcp-url" type="url" name="url" placeholder="${escapeHtml(t("mcp.urlPlaceholder"))}" ${MIN}>
        <label for="mcp-auth-mode">${escapeHtml(t("mcp.authModeLabel"))}</label>
        <select id="mcp-auth-mode" name="auth_mode" data-mcp-auth-mode ${MIN}>
          <option value="none">${escapeHtml(t("mcp.authNone"))}</option>
          <option value="bearer">${escapeHtml(t("mcp.authBearer"))}</option>
          <option value="headers">${escapeHtml(t("mcp.authHeaders"))}</option>
          <option value="oauth">${escapeHtml(t("mcp.authOAuth"))}</option>
        </select>
        <div class="mcp-auth-field" data-mcp-auth-field="bearer" hidden>
          <label for="mcp-bearer-token">${escapeHtml(t("mcp.bearerPlaceholder"))}</label>
          <input id="mcp-bearer-token" type="password" name="bearer_token" placeholder="${escapeHtml(t("mcp.bearerPlaceholder"))}" ${MIN}>
        </div>
        <div class="mcp-auth-field" data-mcp-auth-field="oauth" hidden>
          <label for="mcp-oauth-client-id">${escapeHtml(t("mcp.oauthClientLabel"))}</label>
          <input id="mcp-oauth-client-id" type="text" name="oauth_client_id" placeholder="${escapeHtml(t("mcp.oauthClientPlaceholder"))}" ${MIN}>
        </div>
      </div>
      <details class="mcp-advanced">
        <summary>${escapeHtml(t("mcp.advanced"))}</summary>
        <div class="mcp-advanced-grid">
          <div data-mcp-advanced-fields="stdio">
            <label for="mcp-env">${escapeHtml(t("mcp.envLabel"))}</label>
            <textarea id="mcp-env" name="env" rows="2" placeholder="${escapeHtml(t("mcp.envPlaceholder"))}" ${MIN}></textarea>
          </div>
          <div data-mcp-advanced-fields="remote" hidden>
            <div class="mcp-auth-field" data-mcp-auth-field="headers" hidden>
              <label for="mcp-headers">${escapeHtml(t("mcp.headersLabel"))}</label>
              <textarea id="mcp-headers" name="headers" rows="2" placeholder="${escapeHtml(t("mcp.headersPlaceholder"))}" ${MIN}></textarea>
            </div>
          </div>
          <label for="mcp-scope">${escapeHtml(t("mcp.scopeLabel"))}</label>
          <select id="mcp-scope" name="scope" ${MIN}><option value="global">${escapeHtml(t("settings.mcpScopeGlobal"))}</option><option value="project">${escapeHtml(t("settings.mcpScopeProject"))}</option></select>
          <label for="mcp-project">${escapeHtml(t("mcp.projectLabel"))}</label>
          <input id="mcp-project" type="text" name="project" placeholder="${escapeHtml(t("settings.mcpProjectPlaceholder"))}" ${MIN}>
        </div>
      </details>
      <button type="submit" class="primary-button" ${MIN}>${escapeHtml(t("cordis.addMcp"))}</button>
    </form>
  </div>`;
}

function renderCompactSection(section: string, state: UiState): string {
  const s = state as any;
  switch (section) {
    case "mcp":
      return renderMcpSection(state);
    case "general":
      return `<div class="settings-section"><h3>${escapeHtml(tabLabel("general"))}</h3><p>${escapeHtml(t("settings.generalHint"))}</p></div>`;
    case "providers": {
      const count = Array.isArray(s.providers) ? s.providers.length : 0;
      return `<div class="settings-section"><h3>${escapeHtml(tabLabel("providers"))}</h3><p>${escapeHtml(t("settings.providersCount", { count }))}</p><button type="button" data-action="open-provider-wizard" ${MIN}>${escapeHtml(t("settings.manageProviders"))}</button></div>`;
    }
    case "models":
      return `<div class="settings-section"><h3>${escapeHtml(tabLabel("models"))}</h3><p>${escapeHtml(state.model || "")}</p><button type="button" data-action="open-settings-hub" ${MIN}>${escapeHtml(t("settings.openModelsCatalog"))}</button></div>`;
    case "appearance":
      return hubAppearance(state);
    case "automations":
      return `<div class="settings-section"><h3>${escapeHtml(tabLabel("automations"))}</h3><p class="hint">${escapeHtml(t("settings.automationsDesc"))}</p><button type="button" data-settings="automations" ${MIN}>${escapeHtml(t("settings.openAutomations"))}</button></div>`;
    case "plugins":
      return `<div class="settings-section compact-plugins">${renderPluginsSection(state)}</div>`;
    case "skills":
      return `<div class="settings-section compact-skills">${renderSkillsSection(state)}</div>`;
    case "connectors":
      return hubConnectors(state);
    case "telemetry":
      return `<div class="settings-section compact-telemetry">${renderTelemetryDashboardMarkup(state)}</div>`;
    case "updates":
      return `<div class="settings-section compact-updates">${renderUpdaterSection(NOOP_UPDATE_ACTION, NOOP_UPDATE_ACTION)}</div>`;
    case "shortcuts":
      return `<div class="settings-section"><h3>${escapeHtml(tabLabel("shortcuts"))}</h3><button type="button" data-action="open-settings-hub" ${MIN}>${escapeHtml(t("settings.viewShortcuts"))}</button></div>`;
    case "about":
      return hubAbout(state);
    default:
      return `<div class="settings-section"><p>${escapeHtml(t("settings.selectSection"))}</p></div>`;
  }
}

export function renderSettingsPanel(state: UiState): string {
  const s = state as any;
  const section = String(s.settingsSection ?? "general");
  return `<div class="side-panel-settings settings-panel">
    <div class="settings-panel-header">
      <strong>${escapeHtml(t("settings.title"))}</strong>
      <button type="button" data-action="open-settings-hub" ${MIN}>${escapeHtml(t("settings.openHub"))}</button>
    </div>
    <nav class="settings-tabs" aria-label="${escapeHtml(t("settings.title"))}">
      ${TABS.map(
        (key) =>
          `<button type="button" class="settings-tab ${section === key ? "active" : ""}" data-settings="${key}" ${MIN}>${escapeHtml(tabLabel(key))}</button>`,
      ).join("")}
    </nav>
    <div class="settings-tab-content">${renderCompactSection(section, state)}</div>
  </div>`;
}

function hubGeneral(locale: "en" | "tr", state: UiState): string {
  const maxSteps = Number.isFinite(state.maxAgentSteps) ? state.maxAgentSteps : 64;
  return `<div class="hub-section" data-settings-section="general">
    <h2>${escapeHtml(tabLabel("general"))}</h2>
    <div class="hub-block settings-card">
      <h3>${escapeHtml(t("settings.language"))}</h3>
      <div class="locale-switcher">
        <button type="button" data-set-locale="en" class="ghost-button ${locale === "en" ? "active" : ""}" ${MIN}>${escapeHtml(t("settings.language.en"))}</button>
        <button type="button" data-set-locale="tr" class="ghost-button ${locale === "tr" ? "active" : ""}" ${MIN}>${escapeHtml(t("settings.language.tr"))}</button>
      </div>
      <p class="hint">${escapeHtml(t("settings.generalHint"))}</p>
    </div>
    <div class="hub-block settings-card">
      <h3><label for="settings-max-steps">${escapeHtml(t("settings.maxSteps"))}</label></h3>
      <input id="settings-max-steps" type="number" min="4" max="512" step="1" data-setting="max_agent_steps" value="${escapeHtml(String(maxSteps))}" ${MIN}>
      <p class="hint">${escapeHtml(t("settings.maxStepsHint"))}</p>
    </div>
  </div>`;
}

function hubAppearance(state: UiState): string {
  const options = THEME_OPTIONS.map(
    (opt) =>
      `<option value="${escapeHtml(opt.id)}" ${state.theme === opt.id ? "selected" : ""}>${escapeHtml(opt.label)}</option>`,
  ).join("");
  return `<div class="hub-section" data-settings-section="appearance">
    <h2>${escapeHtml(tabLabel("appearance"))}</h2>
    <div class="hub-block settings-card">
      <h3><label for="settings-theme-select">${escapeHtml(t("settings.theme"))}</label></h3>
      <select id="settings-theme-select" data-setting="theme" ${MIN}>
        ${options}
      </select>
    </div>
    <div class="hub-block settings-card">
      <h3>${escapeHtml(t("settings.mascotAnim"))}</h3>
      <label><input type="checkbox" data-setting="mascot_enabled" ${state.formal ? "" : "checked"} ${MIN}> ${escapeHtml(state.formal ? t("settings.mascotPaused") : t("settings.mascotOn"))}</label>
      <button type="button" class="ghost-button" data-action="toggle-mascot-animation" ${MIN}>${escapeHtml(t("settings.mascotAnim"))}</button>
    </div>
  </div>`;
}

function providerSource(provider: any): "builtin" | "preset" | "custom" {
  const raw = String(provider?.source ?? "").toLowerCase();
  if (raw === "builtin" || raw === "preset" || raw === "custom") return raw;
  if (provider?.builtin) return "builtin";
  return "custom";
}

function providerSourceLabel(source: "builtin" | "preset" | "custom"): string {
  if (source === "builtin") return t("wizard.sourceBuiltin");
  if (source === "preset") return t("wizard.sourcePreset");
  return t("wizard.sourceCustom");
}

function hubProviders(state: UiState): string {
  const s = state as any;
  const providers: any[] = Array.isArray(s.providers) ? s.providers : [];
  // The daemon's managed-provider entries carry only ids and wires, so names
  // and auth hints resolve from the catalog/preset metadata map by provider id.
  const displayMeta = providerDisplayMetaById(state);
  return `<div class="hub-section" data-settings-section="providers">
    <div class="settings-row">
      <h2>${escapeHtml(tabLabel("providers"))}</h2>
      <div class="row-actions">
        <button type="button" class="ghost-button" data-action="open-importer-modal" ${MIN}>${escapeHtml(t("settings.importProviders"))}</button>
        <button type="button" class="primary-button" data-action="open-provider-wizard" ${MIN}>${escapeHtml(t("wizard.openFull"))}</button>
      </div>
    </div>
    <p class="hint">${escapeHtml(t("wizard.multiKeysHint"))}</p>
    <div class="provider-list">
      ${[...providers]
        .sort((a, b) => Number(Boolean(b?.ready)) - Number(Boolean(a?.ready)))
        .map((provider: any, index: number) => {
          const providerId = String(provider?.id ?? "");
          const meta = displayMeta.get(providerId);
          const name = escapeHtml(String(meta?.name || provider?.name || providerId || `provider-${index}`));
          const ready = Boolean(provider?.ready);
          const keyCount = Array.isArray(provider?.keys) ? provider.keys.length : 0;
          const isLocal = Boolean(meta?.local) || Boolean(provider?.local) || String(provider?.wire ?? "").startsWith("ollama");
          const hint = escapeHtml(providerHint(meta?.authMode ?? String(provider?.auth_mode ?? provider?.auth ?? ""), isLocal));
          const sourceKind = providerSource(provider);
          return `<div class="provider-row" data-provider-id="${escapeHtml(providerId)}" data-provider-source="${sourceKind}">
            <div class="provider-row-main">
              <strong>${name}</strong>
              <span class="meta provider-row-hint">${hint}</span>
            </div>
            <div class="provider-row-meta">
              <span class="badge source-badge">${escapeHtml(providerSourceLabel(sourceKind))}</span>
              <span class="badge provider-row-state ${ready ? "ready" : "offline"}">${escapeHtml(ready ? t("status.ready") : t("status.offline"))}</span>
              <span class="hint">${escapeHtml(t("pool.keyCount", { count: keyCount }))}</span>
              <button type="button" class="ghost-button small" data-action="open-provider-wizard" data-provider-id="${escapeHtml(providerId)}" ${MIN}>${escapeHtml(t("wizard.manage"))}</button>
              ${(sourceKind === "custom" || Boolean(provider.base_url) || keyCount > 0) && providerId !== "vultr" ? `<button type="button" class="icon-button small" data-action="delete-provider" data-provider-id="${escapeHtml(providerId)}" title="${escapeHtml(`${t("common.delete")} ${name}`)}" aria-label="${escapeHtml(`${t("common.delete")} ${name}`)}">${escapeHtml("\u2715")}</button>` : ""}
            </div>
          </div>`;
        })
        .join("") || `<div class="empty">${escapeHtml(t("wizard.emptyProviders"))}</div>`}
    </div>
  </div>`;
}

export function renderModelsPage(state: UiState): string {
  const s = state as any;
  const options = collectModelOptions(state);
  const defaultModel = state.model || "";
  const autoRouting = Boolean(s.swarmAutoRouting ?? s.swarm_auto_routing ?? state.orchestratorMode === "auto");
  const overrides = state.swarmRoleOverrides ?? {};
  const filter = state.modelCatalogFilter ?? "";
  const readyOnly = Boolean(state.modelCatalogReadyOnly);
  const q = filter.trim().toLowerCase();
  const filtered = options.filter((item) => {
    if (readyOnly && !item.ready) return false;
    if (!q) return true;
    const hay = `${item.route} ${item.label} ${item.provider} ${item.providerName} ${item.capabilities.join(" ")} ${item.context}`.toLowerCase();
    return hay.includes(q);
  });

  const groups = new Map<string, { provider: string; providerName: string; items: ModelOption[] }>();
  for (const item of filtered) {
    const key = item.provider || "unknown";
    const group = groups.get(key) ?? {
      provider: key,
      providerName: item.providerName || providerDisplayName(state, item.provider),
      items: [],
    };
    group.items.push(item);
    groups.set(key, group);
  }

  const defaultOption = options.find((item) => item.route === defaultModel);
  const defaultLabel = defaultOption
    ? `${defaultOption.providerName} · ${defaultOption.label}`
    : (defaultModel || t("models.noneSelected"));

  const roleCards = ROLE_KEYS.map((role) => {
    const selected = String(overrides?.[role] ?? "");
    const selectedOption = options.find((item) => item.route === selected);
    const selectedLabel = selectedOption
      ? `${selectedOption.providerName} · ${selectedOption.label}`
      : (selected || t("models.autoInherit"));
    const roleLabel = t(`models.role.${role}`);
    const opts = [`<option value="">${escapeHtml(t("models.autoInherit"))}</option>`]
      .concat(
        options.map((item) => {
          const label = `${item.providerName} · ${item.label}${!item.ready ? ` · ${t("status.offline")}` : ""}`;
          return `<option value="${escapeHtml(item.route)}" ${selected === item.route ? "selected" : ""}>${escapeHtml(label)}</option>`;
        }),
      )
      .join("");
    return `<div class="role-routing-card settings-card" data-role-card="${role}">
      <div class="role-routing-head">
        <strong>${escapeHtml(roleLabel)}</strong>
        <span class="hint">${escapeHtml(selected ? selectedLabel : t("models.autoInherit"))}</span>
      </div>
      <label class="sr-only" for="role-select-${role}">${escapeHtml(roleLabel)}</label>
      <select id="role-select-${role}" data-role-select="${role}" ${MIN}>${opts}</select>
    </div>`;
  }).join("");

  const groupsMarkup = [...groups.values()]
    .map((group) => {
      const readyCount = group.items.filter((item) => item.ready).length;
      const rows = group.items
        .map((item) => {
          const active = item.route === defaultModel;
          return `<div class="model-row model-catalog-row ${active ? "active" : ""}" data-model-route="${escapeHtml(item.route)}" data-model-label="${escapeHtml(item.label)}" title="${escapeHtml(item.route)}">
            <span class="status-dot ${item.ready ? "ready" : "muted"}" aria-hidden="true"></span>
            <div class="model-row-main">
              <div class="model-row-title">
                <div class="model-row-name"><strong>${escapeHtml(item.label)}</strong></div>
                <div class="model-row-sub">
                  <span class="model-provider-tag">${escapeHtml(group.providerName)}</span>
                  ${item.context ? `<span class="badge">${escapeHtml(item.context)}</span>` : ""}
                  ${item.capabilities.map((cap) => `<span class="badge">${escapeHtml(cap)}</span>`).join("")}
                </div>
              </div>
            </div>
            <div class="model-row-meta">
              <span class="badge ${item.ready ? "ready" : "offline"}">${escapeHtml(item.ready ? t("status.ready") : t("status.offline"))}</span>
              ${active
                ? `<span class="badge ready default-pill" aria-label="${escapeHtml(t("models.defaultBadge"))}">${escapeHtml(t("models.defaultBadge"))}</span>`
                : `<button type="button" class="ghost-button small default-action" data-action="set-default-model" data-model="${escapeHtml(item.route)}" aria-label="${escapeHtml(t("models.setDefault"))}" ${MIN}>${escapeHtml(t("models.setDefault"))}</button>`}
            </div>
          </div>`;
        })
        .join("");
      return `<section class="model-provider-group" data-model-provider="${escapeHtml(group.provider)}">
        <header class="model-provider-head">
          <strong>${escapeHtml(group.providerName)}</strong>
          <span class="hint">${escapeHtml(t("models.groupCount", { ready: readyCount, total: group.items.length }))}</span>
        </header>
        <div class="models-list">${rows}</div>
      </section>`;
    })
    .join("");

  return `<div class="settings-page models-page">
    <div class="models-page-head">
      <div>
        <h2>${escapeHtml(t("settings.modelsPageTitle"))}</h2>
        <p class="hint">${escapeHtml(t("models.pageSubtitle"))}</p>
      </div>
    </div>
    <div class="models-toolbar" role="toolbar" aria-label="${escapeHtml(tabLabel("models"))}">
      <div class="models-search-field">
        <input type="search" data-models-search aria-label="${escapeHtml(t("models.searchPlaceholder"))}" placeholder="${escapeHtml(t("models.searchPlaceholder"))}" value="${escapeHtml(filter)}" spellcheck="false" ${MIN}>
      </div>
      <label class="toggle-row models-ready-toggle"><input type="checkbox" data-models-ready-only ${readyOnly ? "checked" : ""} ${MIN}> <span>${escapeHtml(t("models.readyOnly"))}</span></label>
      <span class="models-count" data-models-count>${escapeHtml(t("models.count", { shown: filtered.length, total: options.length }))}</span>
      <button type="button" class="primary-button models-connect-button" data-action="open-provider-wizard" ${MIN}>${escapeHtml(t("models.connectProvider"))}</button>
    </div>
    <div class="models-groups" data-models-list>
      ${groupsMarkup || `<div class="empty">${escapeHtml(t("models.noMatch"))}</div>`}
    </div>
    <section class="models-routing-card settings-card" aria-label="${escapeHtml(t("models.roleRouting"))}">
      <div class="models-routing-head">
        <div>
          <h3>${escapeHtml(t("models.roleRouting"))}</h3>
          <p class="hint">${escapeHtml(t("models.roleRoutingDesc"))}</p>
        </div>
        <label class="toggle-row models-auto-toggle">
          <input type="checkbox" data-setting="swarm_auto_routing" ${autoRouting ? "checked" : ""} ${MIN}>
          <span>${escapeHtml(autoRouting ? t("models.autoRoutingOn") : t("models.autoRoutingOff"))}</span>
        </label>
      </div>
      <div class="models-default-summary">
        <span class="hint">${escapeHtml(t("models.defaultModel"))}</span>
        <strong>${escapeHtml(defaultLabel)}</strong>
      </div>
      <div class="role-routing-grid">${roleCards}</div>
    </section>
  </div>`;
}

function hubModels(state: UiState): string {
  return `<div class="hub-section" data-settings-section="models">${renderModelsPage(state)}</div>`;
}

function hubConnectors(state: UiState): string {
  const s = state as any;
  const connectors: any[] = Array.isArray(s.extensions?.connectors) ? s.extensions.connectors : [];
  return `<div class="hub-section" data-settings-section="connectors">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(tabLabel("connectors"))}</h2>
        <p class="hint">${escapeHtml(t("settings.connectorsDesc"))}</p>
      </div>
      <div class="row-actions">
        <button type="button" class="ghost-button small" data-action="open-config-folder" data-config-kind="mcp" ${MIN}>${escapeHtml(t("mcp.openConfigFolder"))}</button>
        <button type="button" class="primary-button small" data-action="open-raw-config" data-config-kind="mcp" ${MIN}>${escapeHtml(t("mcp.openRawConfig"))}</button>
      </div>
    </div>
    <div class="connector-list settings-card">
      ${connectors
        .map((connector: any) => {
          const name = String(connector?.name ?? "connector");
          const desc = String(connector?.description ?? "");
          const env = String(connector?.credential_env ?? connector?.env ?? "");
          return `<div class="side-item connector-card">
            <span class="row"><span class="name">${escapeHtml(name)}</span>${env ? `<span class="badge">${escapeHtml(env)}</span>` : ""}</span>
            <span class="meta">${escapeHtml(desc)}</span>
          </div>`;
        })
        .join("") || `<div class="empty">${escapeHtml(t("cordis.noConnectors"))}</div>`}
    </div>
  </div>`;
}

function hubAutomations(state: UiState): string {
  return `<div class="hub-section" data-settings-section="automations">
    <div class="settings-row"><div><h2>${escapeHtml(tabLabel("automations"))}</h2><p class="hint">${escapeHtml(t("settings.automationsDesc"))}</p></div></div>
    <div class="hub-automations-inline">${renderAutomationsPage(state)}</div>
  </div>`;
}

function hubPrivacy(state: UiState): string {
  const privacyUrl = "https://ftooling.dev/fcode/privacy";
  return `<div class="hub-section" data-settings-section="telemetry">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(t("settings.privacyTitle"))}</h2>
        <p class="hint">${escapeHtml(t("settings.privacyIntro"))}</p>
      </div>
      <a class="ghost-button small" href="${privacyUrl}" target="_blank" rel="noopener noreferrer" data-external-link="1">${escapeHtml(t("settings.privacyPolicy"))}</a>
    </div>
    ${renderTelemetryDashboardMarkup(state)}
  </div>`;
}

function hubShortcuts(): string {
  const shortcuts: Array<[string, string]> = [
    [t("settings.sc.palette"), "Ctrl/Cmd + K"],
    [t("settings.sc.sidebar"), "Ctrl/Cmd + B"],
    [t("settings.sc.newChat"), "Ctrl/Cmd + N"],
    [t("settings.sc.newWindow"), "Ctrl/Cmd + Shift + N"],
    [t("settings.sc.settings"), "Ctrl/Cmd + ,"],
  ];
  return `<div class="hub-section" data-settings-section="shortcuts">
    <h2>${escapeHtml(tabLabel("shortcuts"))}</h2>
    <div class="settings-card">
      <table class="shortcut-table">
        <tbody>
          ${shortcuts
            .map(
              ([label, keys]) =>
                `<tr><td>${escapeHtml(label)}</td><td><kbd>${escapeHtml(keys)}</kbd></td></tr>`,
            )
            .join("")}
        </tbody>
      </table>
    </div>
  </div>`;
}

function hubAbout(state: UiState): string {
  const info = state.systemInfo ?? {};
  const version = `v${String(info.version ?? (state as any).version ?? "").replace(/^v/i, "")}`;
  const website = "https://ftooling.dev/fcode/";
  const docs = "https://ftooling.dev/fcode/getting-started";
  const repo = "https://github.com/ftooling/fcode";
  const privacy = "https://ftooling.dev/fcode/privacy";
  const external = `<span class="external-icon" aria-hidden="true">↗</span>`;
  return `<div class="hub-section" data-settings-section="about">
    <div class="about-hero settings-card">
      <div class="about-brand-mark" data-brand-slot="about">${renderBrandMarkMarkup(52)}</div>
      <div class="about-hero-copy">
        <div class="about-wordmark-row">
          <span class="about-wordmark wordmark" data-wordmark="about" data-formal="${escapeHtml(WORDMARK.formal)}" data-playful="${escapeHtml(WORDMARK.playful)}" role="button" tabindex="0" aria-pressed="false" aria-label="${escapeHtml(WORDMARK.formal)}">${renderWordmarkMarkup()}</span>
          <span class="about-alias">${escapeHtml(WORDMARK.playful)}</span>
          <span class="badge ready about-version-badge">${escapeHtml(version)}</span>
        </div>
        <h2>${escapeHtml(t("settings.aboutFcode", { version }))}</h2>
        <p class="hint">${escapeHtml(t("settings.aboutBody"))}</p>
        <p class="hint">${escapeHtml(t("settings.aboutTagline"))}</p>
      </div>
      <button type="button" class="primary-button small" data-action="about-copy-system-info" ${MIN}>${escapeHtml(t("settings.aboutCopySystemInfo"))}</button>
    </div>
    <dl class="about-facts settings-card">
      <div><dt>${escapeHtml(t("settings.aboutVersion"))}</dt><dd><code>${escapeHtml(version)}</code></dd></div>
      <div><dt>${escapeHtml(t("settings.aboutCommit"))}</dt><dd><code>${escapeHtml(String(info.commit ?? "unknown"))}</code></dd></div>
      <div><dt>${escapeHtml(t("settings.aboutTarget"))}</dt><dd><code>${escapeHtml(String(info.target ?? "unknown"))}</code></dd></div>
      <div><dt>${escapeHtml(t("settings.aboutOsArch"))}</dt><dd><code>${escapeHtml(`${String(info.os ?? "unknown")} / ${String(info.arch ?? "unknown")}`)}</code></dd></div>
      <div><dt>${escapeHtml(t("settings.aboutRuntime"))}</dt><dd><code>${escapeHtml(`${String(info.runtime ?? "unknown")}${info.tauri ? ` / ${info.tauri}` : ""}`)}</code></dd></div>
      <div><dt>${escapeHtml(t("settings.aboutDaemon"))}</dt><dd><code>${escapeHtml(String(info.daemon ?? "fcode-daemon"))}</code></dd></div>
      <div class="about-fact-static"><dt>${escapeHtml(t("settings.aboutLicenseLabel"))}</dt><dd><span class="badge license-badge" data-license-badge="1">${escapeHtml(t("settings.aboutLicenseValue"))}</span></dd></div>
    </dl>
    <section class="about-links settings-card" aria-label="${escapeHtml(t("settings.aboutLinksTitle"))}">
      <h3>${escapeHtml(t("settings.aboutLinksTitle"))}</h3>
      <div class="about-link-grid">
        <a href="${website}" target="_blank" rel="noopener noreferrer" data-external-link="1">${escapeHtml(t("settings.aboutWebsite"))}${external}</a>
        <a href="${repo}" target="_blank" rel="noopener noreferrer" data-external-link="1">${escapeHtml(t("settings.aboutRepository"))}${external}</a>
        <a href="${docs}" target="_blank" rel="noopener noreferrer" data-external-link="1">${escapeHtml(t("settings.aboutDocumentation"))}${external}</a>
        <a href="${privacy}" target="_blank" rel="noopener noreferrer" data-external-link="1">${escapeHtml(t("settings.aboutPrivacy"))}${external}</a>
        <a href="https://github.com/ftooling/fcode/blob/main/LICENSE" target="_blank" rel="noopener noreferrer" data-external-link="1">${escapeHtml(t("settings.aboutLicenseLink"))}${external}</a>
        <button type="button" class="link-button" data-action="about-release-notes" ${MIN}>${escapeHtml(t("settings.aboutReleaseNotes"))}</button>
        <button type="button" class="link-button" data-action="about-report-bug" ${MIN}>${escapeHtml(t("settings.aboutReportBug"))}</button>
        <button type="button" class="link-button" data-action="about-check-updates" ${MIN}>${escapeHtml(t("settings.aboutCheckUpdates"))}</button>
      </div>
    </section>
  </div>`;
}

function renderHubSection(section: SettingsSection, state: UiState, locale: "en" | "tr"): string {
  switch (String(section)) {
    case "appearance":
      return hubAppearance(state);
    case "providers":
      return hubProviders(state);
    case "models":
      return hubModels(state);
    case "mcp":
      return `<div class="hub-section" data-settings-section="mcp">
        <div class="settings-row"><div><h2>${escapeHtml(tabLabel("mcp"))}</h2><p class="hint">${escapeHtml(t("mcp.pageSubtitle"))}</p></div></div>
        ${renderMcpSection(state)}
      </div>`;
    case "plugins":
      return `<div class="hub-section" data-settings-section="plugins">
        <div class="settings-row"><div><h2>${escapeHtml(tabLabel("plugins"))}</h2><p class="hint">${escapeHtml(t("plugins.managerDesc"))}</p></div></div>
        <div class="hub-plugins">${renderPluginsSection(state)}</div>
      </div>`;
    case "skills":
      return `<div class="hub-section" data-settings-section="skills">
        <div class="settings-row"><div><h2>${escapeHtml(tabLabel("skills"))}</h2><p class="hint">${escapeHtml(t("skills.desc"))}</p></div></div>
        <div class="hub-plugins">${renderSkillsSection(state)}</div>
      </div>`;
    case "connectors":
      return hubConnectors(state);
    case "automations":
      return hubAutomations(state);
    case "telemetry":
      return hubPrivacy(state);
    case "updates":
      return `<div class="hub-section" data-settings-section="updates">
        <div class="settings-row"><div><h2>${escapeHtml(tabLabel("updates"))}</h2><p class="hint">${escapeHtml(t("updater.modalDesc"))}</p></div></div>
        <div class="hub-updates">${renderUpdaterSection(NOOP_UPDATE_ACTION, NOOP_UPDATE_ACTION)}</div>
      </div>`;
    case "shortcuts":
      return hubShortcuts();
    case "about":
      return hubAbout(state);
    case "general":
    default:
      return hubGeneral(locale, state);
  }
}

export function renderSettingsHubModal(state: UiState): string {
  const s = state as any;
  const section = String(s.settingsSection ?? "general") as SettingsSection;
  const locale = getLocale();
  const nav = HUB_NAV.map((key) => {
    const label = hubNavLabel(key);
    return `<button type="button" class="hub-nav-item ${String(section) === key ? "active" : ""}" data-settings="${key}"${String(section) === key ? ' aria-current="page"' : ""} ${MIN}>${escapeHtml(label)}</button>`;
  }).join("");

  return `<div class="settings-hub-wrap" data-settings-hub-modal>
    <div class="settings-row">
      <h2>${escapeHtml(t("settings.title"))}</h2>
      <button type="button" class="icon-button" data-close-modal="1" aria-label="${escapeHtml(t("common.close"))}">×</button>
    </div>
    <div class="settings-hub">
      <nav class="settings-hub-nav" aria-label="${escapeHtml(t("settings.sectionsAria"))}">${nav}</nav>
      <div class="settings-hub-pane">${renderHubSection(section, state, locale)}</div>
    </div>
  </div>`;
}

export function renderSettingsPage(state: UiState): string {
  const s = state as any;
  const section = String(s.settingsSection ?? "general") as SettingsSection;
  const locale = getLocale();
  const nav = HUB_NAV.map((key) => {
    const label = hubNavLabel(key);
    return `<button type="button" class="hub-nav-item ${String(section) === key ? "active" : ""}" data-settings="${key}"${String(section) === key ? ' aria-current="page"' : ""} ${MIN}>${escapeHtml(label)}</button>`;
  }).join("");

  return `<div class="settings-page appshell-settings" data-settings-section-active="${escapeHtml(section)}">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(t("settings.title"))}</h2>
        <p class="hint">${escapeHtml(t("settings.pageSubtitle"))}</p>
      </div>
    </div>
    <div class="settings-hub settings-appshell-layout">
      <nav class="settings-hub-nav settings-appshell-nav" aria-label="${escapeHtml(t("settings.sectionsAria"))}">${nav}</nav>
      <div class="settings-hub-pane settings-appshell-pane">${renderHubSection(section, state, locale)}</div>
    </div>
  </div>`;
}

export function renderMcpPage(state: UiState): string {
  const runtime = (state as any).mcpRuntime;
  const sessions = (Array.isArray(runtime?.sessions) ? runtime.sessions : []).filter(
    (session: any) => Array.isArray(session?.tools) && session.tools.length > 0,
  );
  const connectedCount = sessions.reduce((sum: number, session: any) => sum + (session.tools?.length ?? 0), 0);
  const connectedMarkup = connectedCount === 0
    ? `<section class="mcp-connected-section mcp-connected-empty" data-mcp-connected-empty>
        <div class="settings-row"><h3>${escapeHtml(t("mcp.connectedTools"))}</h3><span class="badge">0</span></div>
        <p class="hint">${escapeHtml(t("mcp.noConnectedTools"))}</p>
      </section>`
    : `<section class="mcp-connected-section" data-mcp-connected>
        <div class="settings-row"><h3>${escapeHtml(t("mcp.connectedTools"))}</h3><span class="badge">${connectedCount}</span></div>
        <div class="mcp-connected-list">${sessions.map((session: any) =>
          `<div class="mcp-connected-session" data-mcp-session="${escapeHtml(String(session.session_id ?? ""))}">
            <span class="mcp-connected-session-id">${escapeHtml(String(session.session_id ?? ""))}</span>
            ${(Array.isArray(session.tools) ? session.tools : []).map((tool: any) =>
              `<div class="mcp-connected-tool"><strong>${escapeHtml(String(tool.name ?? ""))}</strong><span class="hint">${escapeHtml(String(tool.server ?? ""))} · ${escapeHtml(String(tool.tool ?? ""))}${tool.description ? ` · ${escapeHtml(String(tool.description))}` : ""}</span></div>`,
            ).join("")}
          </div>`,
        ).join("")}</div>
      </section>`;
  return `<div class="settings-page mcp-page">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(tabLabel("mcp"))}</h2>
        <p class="hint">${escapeHtml(t("mcp.pageSubtitle"))}</p>
      </div>
    </div>
    ${connectedMarkup}
    ${renderMcpSection(state)}
  </div>`;
}
