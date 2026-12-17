// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { getLocale, t } from "../i18n";
import { escapeHtml } from "../lib/format";
import { THEME_OPTIONS } from "../lib/themes";
import type { McpServer, SettingsSection, UiState } from "../state/types";
import { renderPluginsManagerMarkup } from "./plugins-view";
import { renderTelemetryDashboardMarkup } from "./telemetry-dashboard";
import { renderUpdaterSection } from "./updater-modal";

const MIN = 'style="min-height:28px;"';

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

function modelLabel(item: any): string {
  return String(item?.label ?? item?.display_name ?? item?.name ?? modelRoute(item) ?? "model");
}

function modelContext(item: any): string {
  const ctx = item?.context_window ?? item?.contextWindow ?? item?.context;
  if (typeof ctx === "number" && Number.isFinite(ctx)) return `${Math.round(ctx / 1024)}k ctx`;
  if (typeof ctx === "string" && ctx.trim()) return ctx;
  return "";
}

function modelCapabilities(item: any): string[] {
  const caps = asArray(item?.capabilities ?? item?.tags ?? item?.modes);
  const out = caps.map((c) => String(c)).filter(Boolean);
  if (item?.reasoning) out.push("reasoning");
  if (item?.vision) out.push("vision");
  if (item?.tool_use || item?.tools) out.push("tools");
  return [...new Set(out)].slice(0, 4);
}

function isModelReady(item: any): boolean {
  if (typeof item?.ready === "boolean") return item.ready;
  if (typeof item?.enabled === "boolean") return item.enabled;
  if (typeof item?.status === "string") return item.status === "ready" || item.status === "active";
  return true;
}

function collectModelOptions(state: UiState): Array<{ route: string; label: string; provider: string; ready: boolean; capabilities: string[]; context: string; raw: any }> {
  const s = state as any;
  const rawModels = [...asArray(s.models), ...asArray(s.modelProfiles)];
  const seen = new Set<string>();
  const out: Array<{ route: string; label: string; provider: string; ready: boolean; capabilities: string[]; context: string; raw: any }> = [];
  for (const item of rawModels) {
    const route = modelRoute(item);
    if (!route || seen.has(route)) continue;
    seen.add(route);
    out.push({
      route,
      label: modelLabel(item),
      provider: String(item?.provider ?? item?.provider_id ?? route.split("/")[0] ?? ""),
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
      const id = String(m ?? "").trim();
      if (!id) continue;
      const route = id.includes("/") ? id : (pid ? `${pid}/${id}` : id);
      if (seen.has(route)) continue;
      seen.add(route);
      out.push({
        route,
        label: id,
        provider: pid || route.split("/")[0] || "",
        ready: Boolean(provider?.ready ?? true),
        capabilities: [],
        context: "",
        raw: { id, provider: pid },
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
    <div class="section-title"><span>${escapeHtml(t("cordis.mcp"))}</span></div>
    <div class="mcp-server-list">
      ${servers
        .map((server, index) => {
          const s = server as any;
          const name = String(server?.name ?? `server-${index}`);
          const transport = String(s?.transport ?? (s?.url ? "streamable_http" : "stdio"));
          const enabled = s?.enabled !== false && s?.status !== "disabled";
          const status = enabled ? (String(s?.status ?? "ready")) : "disabled";
          const hasAuth = Boolean(s?.has_auth ?? s?.auth ?? s?.bearer_token ?? s?.headers);
          const meta = transport === "stdio"
            ? `${escapeHtml(server.scope ?? "global")} · ${escapeHtml(String(server.command ?? ""))}`
            : `${escapeHtml(server.scope ?? "global")} · ${escapeHtml(String(s?.url ?? ""))}`;
          return `<div class="side-item mcp-server-card" data-mcp-name="${escapeHtml(name)}">
            <span class="row">
              <span class="name"><span class="status-dot ${status === "ready" || status === "connected" ? "ready" : "muted"}" aria-hidden="true"></span>${escapeHtml(name)}</span>
              <span class="row-actions">
                <span class="badge transport-badge">${escapeHtml(transport)}</span>
                ${hasAuth ? `<span class="badge auth-badge">auth</span>` : ""}
                <span class="badge ${enabled ? "ready" : ""}">${escapeHtml(status)}</span>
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
      <label for="mcp-name">${escapeHtml(t("common.name"))}</label>
      <input id="mcp-name" type="text" name="name" placeholder="${escapeHtml(t("settings.mcpNamePlaceholder"))}" ${MIN}>
      <label for="mcp-transport">${escapeHtml(t("mcp.transportLabel"))}</label>
      <select id="mcp-transport" name="transport" data-mcp-transport ${MIN}>
        <option value="stdio">stdio (local process)</option>
        <option value="streamable_http">streamable_http (remote MCP)</option>
        <option value="sse">sse (remote MCP)</option>
      </select>
      <div class="mcp-transport-fields" data-mcp-fields="stdio">
        <label for="mcp-command">Command</label>
        <input id="mcp-command" type="text" name="command" placeholder="${escapeHtml(t("settings.mcpCommandPlaceholder"))}" ${MIN}>
        <label for="mcp-args">Arguments</label>
        <input id="mcp-args" type="text" name="args" placeholder="${escapeHtml(t("mcp.argsPlaceholder"))}" ${MIN}>
      </div>
      <div class="mcp-transport-fields" data-mcp-fields="remote">
        <label for="mcp-url">URL</label>
        <input id="mcp-url" type="url" name="url" placeholder="${escapeHtml(t("mcp.urlPlaceholder"))}" ${MIN}>
        <label for="mcp-auth-mode">${escapeHtml(t("mcp.authModeLabel"))}</label>
        <select id="mcp-auth-mode" name="auth_mode" data-mcp-auth-mode ${MIN}>
          <option value="none">Auth: none</option>
          <option value="bearer">Auth: bearer token</option>
          <option value="headers">Auth: custom headers</option>
          <option value="oauth">Auth: OAuth</option>
        </select>
        <label class="sr-only" for="mcp-bearer-token">${escapeHtml(t("mcp.bearerPlaceholder"))}</label>
        <input id="mcp-bearer-token" type="password" name="bearer_token" placeholder="${escapeHtml(t("mcp.bearerPlaceholder"))}" ${MIN}>
        <label class="sr-only" for="mcp-headers">${escapeHtml(t("mcp.headersPlaceholder"))}</label>
        <textarea id="mcp-headers" name="headers" rows="2" placeholder="${escapeHtml(t("mcp.headersPlaceholder"))}" ${MIN}></textarea>
      </div>
      <label class="sr-only" for="mcp-scope">${escapeHtml(t("wizard.scope"))}</label>
      <select id="mcp-scope" name="scope" ${MIN}><option value="global">${escapeHtml(t("settings.mcpScopeGlobal"))}</option><option value="project">${escapeHtml(t("settings.mcpScopeProject"))}</option></select>
      <label class="sr-only" for="mcp-project">${escapeHtml(t("settings.mcpProjectPlaceholder"))}</label>
      <input id="mcp-project" type="text" name="project" placeholder="${escapeHtml(t("settings.mcpProjectPlaceholder"))}" ${MIN}>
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
      return `<div class="settings-section"><h3>${escapeHtml(tabLabel("automations"))}</h3><button type="button" data-action="open-automations" ${MIN}>${escapeHtml(t("automation.title"))}</button></div>`;
    case "plugins":
      return `<div class="settings-section compact-plugins">${renderPluginsManagerMarkup(state)}</div>`;
    case "skills":
      return `<div class="settings-section"><h3>${escapeHtml(tabLabel("skills"))}</h3><button type="button" data-action="open-settings-hub" ${MIN}>${escapeHtml(t("settings.manageSkills"))}</button></div>`;
    case "connectors":
      return `<div class="settings-section"><h3>${escapeHtml(tabLabel("connectors"))}</h3><button type="button" data-action="open-settings-hub" ${MIN}>${escapeHtml(t("settings.manageConnectors"))}</button></div>`;
    case "telemetry":
      return `<div class="settings-section compact-telemetry">${renderTelemetryDashboardMarkup(state)}</div>`;
    case "updates":
      return `<div class="settings-section compact-updates">${renderUpdaterSection(NOOP_UPDATE_ACTION, NOOP_UPDATE_ACTION)}</div>`;
    case "shortcuts":
      return `<div class="settings-section"><h3>${escapeHtml(tabLabel("shortcuts"))}</h3><button type="button" data-action="open-settings-hub" ${MIN}>${escapeHtml(t("settings.viewShortcuts"))}</button></div>`;
    case "about":
      return `<div class="settings-section"><h3>${escapeHtml(tabLabel("about"))}</h3><p>fcode ${escapeHtml(String((state as any).version ?? ""))}</p></div>`;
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

function hubGeneral(locale: "en" | "tr"): string {
  return `<div class="hub-section">
    <h2>${escapeHtml(tabLabel("general"))}</h2>
    <div class="hub-block settings-card">
      <h3>${escapeHtml(t("settings.language"))}</h3>
      <div class="locale-switcher">
        <button type="button" data-set-locale="en" class="ghost-button ${locale === "en" ? "active" : ""}" ${MIN}>${escapeHtml(t("settings.language.en"))}</button>
        <button type="button" data-set-locale="tr" class="ghost-button ${locale === "tr" ? "active" : ""}" ${MIN}>${escapeHtml(t("settings.language.tr"))}</button>
      </div>
      <p class="hint">${escapeHtml(t("settings.generalHint"))}</p>
    </div>
  </div>`;
}

function hubAppearance(state: UiState): string {
  const options = THEME_OPTIONS.map(
    (opt) =>
      `<option value="${escapeHtml(opt.id)}" ${state.theme === opt.id ? "selected" : ""}>${escapeHtml(opt.label)}</option>`,
  ).join("");
  return `<div class="hub-section">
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

function hubProviders(state: UiState): string {
  const s = state as any;
  const providers: any[] = Array.isArray(s.providers) ? s.providers : [];
  return `<div class="hub-section">
    <div class="settings-row">
      <h2>${escapeHtml(tabLabel("providers"))}</h2>
      <div class="row-actions">
        <button type="button" class="ghost-button" data-action="open-importer-modal" ${MIN}>1-Click Import (Claude / Codex / OpenCode)</button>
        <button type="button" class="primary-button" data-action="open-provider-wizard" ${MIN}>${escapeHtml(t("wizard.openFull"))}</button>
      </div>
    </div>
    <p>${escapeHtml(t("wizard.multiKeysHint"))}</p>
    <div class="provider-list">
      ${providers
        .map((provider: any, index: number) => {
          const name = escapeHtml(String(provider?.name ?? provider?.id ?? `provider-${index}`));
          const url = escapeHtml(String(provider?.base_url ?? ""));
          const ready = Boolean(provider?.ready);
          const keyCount = Array.isArray(provider?.keys) ? provider.keys.length : 0;
          const wire = escapeHtml(String(provider?.wire ?? "openai_chat"));
          return `<div class="provider-row">
            <div class="provider-row-main">
              <strong>${name}</strong>
              <span class="meta">${url}</span>
            </div>
            <div class="provider-row-meta">
              <span class="badge wire-badge">${wire}</span>
              <span class="badge ${ready ? "ready" : ""}">${escapeHtml(ready ? t("status.ready") : t("status.offline"))}</span>
              <span class="hint">${escapeHtml(t("pool.keyCount", { count: keyCount }))}</span>
              <button type="button" class="ghost-button small" data-action="open-provider-wizard" data-provider-id="${escapeHtml(String(provider?.id ?? ""))}" ${MIN}>${escapeHtml(t("wizard.manage"))}</button>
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
    const hay = `${item.route} ${item.label} ${item.provider} ${item.capabilities.join(" ")} ${item.context}`.toLowerCase();
    return hay.includes(q);
  });

  const roleCards = ROLE_KEYS.map((role) => {
    const selected = String(overrides?.[role] ?? "");
    const opts = [`<option value="">Auto / inherit default</option>`]
      .concat(
        options.map((item) => {
          const label = `${item.label} (${item.route})${!item.ready ? " — offline" : ""}`;
          return `<option value="${escapeHtml(item.route)}" ${selected === item.route ? "selected" : ""}>${escapeHtml(label)}</option>`;
        }),
      )
      .join("");
    return `<div class="role-routing-card settings-card" data-role-card="${role}">
      <div class="role-routing-head">
        <strong>${escapeHtml(role.charAt(0).toUpperCase() + role.slice(1))}</strong>
        <span class="hint">${escapeHtml(selected || "Auto")}</span>
      </div>
      <label class="sr-only" for="role-select-${role}">${escapeHtml(role)} model</label>
      <select id="role-select-${role}" data-role-select="${role}" ${MIN}>${opts}</select>
    </div>`;
  }).join("");

  return `<div class="settings-page models-page">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(tabLabel("models"))} · ${escapeHtml(t("settings.catalogTitle"))}</h2>
        <p class="hint">${escapeHtml(t("models.pageSubtitle"))}</p>
      </div>
      <label class="toggle-row"><input type="checkbox" data-setting="swarm_auto_routing" ${autoRouting ? "checked" : ""} ${MIN}> <span>${escapeHtml(t("settings.swarmAuto"))}</span></label>
    </div>
    <div class="models-toolbar">
      <input type="search" data-models-search aria-label="${escapeHtml(t("models.searchPlaceholder"))}" placeholder="${escapeHtml(t("models.searchPlaceholder"))}" value="${escapeHtml(filter)}" ${MIN}>
      <label class="toggle-row"><input type="checkbox" data-models-ready-only ${readyOnly ? "checked" : ""} ${MIN}> <span>${escapeHtml(t("models.readyOnly"))}</span></label>
      <span class="hint">${filtered.length} / ${options.length} models</span>
    </div>
    <div class="models-list" data-models-list>
      ${filtered.map((item) => {
        const active = item.route === defaultModel;
        return `<div class="model-row ${active ? "active" : ""}" data-model-route="${escapeHtml(item.route)}">
          <div class="model-row-main">
            <span class="status-dot ${item.ready ? "ready" : "muted"}" aria-hidden="true"></span>
            <div class="model-row-title">
              <div class="model-row-name"><strong>${escapeHtml(item.label)}</strong> ${active ? `<span class="badge ready">${escapeHtml(t("models.defaultBadge"))}</span>` : ""}</div>
              <div class="meta">${escapeHtml(item.route)}</div>
            </div>
          </div>
          <div class="model-row-meta">
            ${item.context ? `<span class="badge">${escapeHtml(item.context)}</span>` : ""}
            ${item.capabilities.map((cap) => `<span class="badge">${escapeHtml(cap)}</span>`).join("")}
            <span class="badge ${item.ready ? "ready" : ""}">${escapeHtml(item.ready ? "ready" : "offline")}</span>
            <button type="button" class="ghost-button small" data-action="set-default-model" data-model="${escapeHtml(item.route)}" ${active ? "disabled" : ""} ${MIN}>${escapeHtml(active ? t("models.defaultBadge") : t("models.setDefault"))}</button>
          </div>
        </div>`;
      }).join("") || `<div class="empty">${escapeHtml(t("models.noMatch"))}</div>`}
    </div>
    <div class="section-title"><span>${escapeHtml(t("models.roleRouting"))}</span></div>
    <p class="hint">${escapeHtml(t("models.roleRoutingDesc"))}</p>
    <div class="role-routing-grid">${roleCards}</div>
  </div>`;
}

function hubModels(state: UiState): string {
  return `<div class="hub-section">${renderModelsPage(state)}</div>`;
}

function hubSkills(): string {
  return `<div class="hub-section">
    <h2>${escapeHtml(tabLabel("skills"))}</h2>
    <p>${escapeHtml(t("settings.skillsDesc"))}</p>
    <button type="button" data-action="open-settings-hub" ${MIN}>${escapeHtml(t("settings.addSkill"))}</button>
  </div>`;
}

function hubConnectors(): string {
  return `<div class="hub-section">
    <h2>${escapeHtml(tabLabel("connectors"))}</h2>
    <p>${escapeHtml(t("settings.connectorsDesc"))}</p>
    <button type="button" data-action="open-settings-hub" ${MIN}>${escapeHtml(t("settings.addConnector"))}</button>
  </div>`;
}

function hubAutomations(): string {
  return `<div class="hub-section">
    <h2>${escapeHtml(tabLabel("automations"))}</h2>
    <p>${escapeHtml(t("settings.automationsDesc"))}</p>
    <a class="hub-link" data-action="open-automations" href="#" ${MIN}>${escapeHtml(t("settings.openAutomations"))}</a>
  </div>`;
}

function hubPrivacy(state: UiState): string {
  return `<div class="hub-section">
    <h2>Privacy & Telemetry</h2>
    <p class="hint">Control local diagnostics and optional OTLP export. Sensitive values are redacted before export.</p>
    ${renderTelemetryDashboardMarkup(state)}
  </div>`;
}

function hubShortcuts(): string {
  const shortcuts: Array<[string, string]> = [
    [t("settings.sc.palette"), "Ctrl/Cmd + K"],
    [t("settings.sc.sidebar"), "Ctrl/Cmd + B"],
    [t("settings.sc.newChat"), "Ctrl/Cmd + N"],
    [t("settings.sc.settings"), "Ctrl/Cmd + ,"],
  ];
  return `<div class="hub-section">
    <h2>${escapeHtml(tabLabel("shortcuts"))}</h2>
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
  </div>`;
}

function hubAbout(state: UiState): string {
  const version = escapeHtml(String((state as any).version ?? ""));
  return `<div class="hub-section">
    <h2>${escapeHtml(tabLabel("about"))}</h2>
    <div class="settings-card">
      <p><strong>fcode</strong> ${version}</p>
      <p>${escapeHtml(t("settings.aboutBody"))}</p>
    </div>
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
      return renderMcpSection(state);
    case "plugins":
      return `<div class="hub-plugins">${renderPluginsManagerMarkup(state)}</div>`;
    case "skills":
      return hubSkills();
    case "connectors":
      return hubConnectors();
    case "automations":
      return hubAutomations();
    case "telemetry":
      return hubPrivacy(state);
    case "updates":
      return `<div class="hub-updates">${renderUpdaterSection(NOOP_UPDATE_ACTION, NOOP_UPDATE_ACTION)}</div>`;
    case "shortcuts":
      return hubShortcuts();
    case "about":
      return hubAbout(state);
    case "general":
    default:
      return hubGeneral(locale);
  }
}

export function renderSettingsHubModal(state: UiState): string {
  const s = state as any;
  const section = String(s.settingsSection ?? "general") as SettingsSection;
  const locale = getLocale();
  const nav = HUB_NAV.map((key) => {
    const label = key === "telemetry" ? "Privacy & Telemetry" : tabLabel(key);
    if (key === "automations") {
      return `<button type="button" class="hub-nav-item" data-action="open-automations" ${MIN}>${escapeHtml(label)}</button>`;
    }
    return `<button type="button" class="hub-nav-item ${String(section) === key ? "active" : ""}" data-settings="${key}" ${MIN}>${escapeHtml(label)}</button>`;
  }).join("");

  return `<div class="settings-hub-wrap" data-settings-hub-modal>
    <div class="settings-row">
      <h2>${escapeHtml(t("settings.title"))}</h2>
      <button type="button" class="icon-button" data-close-modal="1" aria-label="${escapeHtml(t("common.close"))}">×</button>
    </div>
    <div class="settings-hub">
      <nav class="settings-hub-nav" aria-label="Settings sections">${nav}</nav>
      <div class="settings-hub-pane">${renderHubSection(section, state, locale)}</div>
    </div>
  </div>`;
}

export function renderSettingsPage(state: UiState): string {
  const s = state as any;
  const section = String(s.settingsSection ?? "general") as SettingsSection;
  const locale = getLocale();
  const nav = HUB_NAV.map((key) => {
    const label = key === "telemetry" ? "Privacy & Telemetry" : tabLabel(key);
    if (key === "automations") {
      return `<button type="button" class="hub-nav-item" data-action="open-automations" ${MIN}>${escapeHtml(label)}</button>`;
    }
    return `<button type="button" class="hub-nav-item ${String(section) === key ? "active" : ""}" data-settings="${key}" ${MIN}>${escapeHtml(label)}</button>`;
  }).join("");

  return `<div class="settings-page appshell-settings">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(t("settings.title"))}</h2>
        <p class="hint">Manage language, themes, providers, models, privacy, updates, and shortcuts.</p>
      </div>
    </div>
    <div class="settings-hub settings-appshell-layout">
      <nav class="settings-hub-nav settings-appshell-nav" aria-label="Settings sections">${nav}</nav>
      <div class="settings-hub-pane settings-appshell-pane">${renderHubSection(section, state, locale)}</div>
    </div>
  </div>`;
}

export function renderMcpPage(state: UiState): string {
  return `<div class="settings-page mcp-page">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(tabLabel("mcp"))}</h2>
        <p class="hint">${escapeHtml(t("mcp.pageSubtitle"))}</p>
      </div>
    </div>
    ${renderMcpSection(state)}
  </div>`;
}
