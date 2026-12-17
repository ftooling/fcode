// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import type { UiState } from "../state/types";

const MIN = 'style="min-height:28px;"';

function numericCount(value: any): number {
  if (Array.isArray(value)) return value.length;
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (value && typeof value === "object" && Array.isArray(value.items)) return value.items.length;
  return 0;
}

function asArray(value: any): any[] {
  return Array.isArray(value) ? value : [];
}

function normalizePlugins(state: UiState): any[] {
  const s = state as any;
  const runtime = s.pluginsRuntime ?? {};
  const snapshot = runtime.snapshot ?? runtime;
  const raw: any[] = [
    ...asArray(snapshot?.plugins),
    ...asArray(runtime?.plugins),
    ...asArray(s?.extensions?.plugins),
  ];
  const seen = new Set<string>();
  const out: any[] = [];
  for (const plugin of raw) {
    const name = String(plugin?.name ?? plugin?.id ?? "").trim();
    if (!name || seen.has(name)) continue;
    seen.add(name);
    const enabled = plugin?.enabled !== undefined ? Boolean(plugin.enabled) : plugin?.status !== "disabled";
    out.push({ ...plugin, name, id: String(plugin?.id ?? name), enabled, source: plugin?.source ?? "plugin" });
  }

  // Built-in skills/plugins (including /swarm) exposed by extensions.
  const builtinSkills = [...asArray(s?.extensions?.skills), ...asArray(s?.extensions?.builtin_plugins), ...asArray(s?.builtin_plugins)];
  for (const skill of builtinSkills) {
    const name = String(skill?.name ?? skill?.id ?? skill?.command ?? "").trim();
    if (!name) continue;
    const key = `builtin:${name}`;
    if (seen.has(key) || seen.has(name)) continue;
    seen.add(key);
    out.push({
      ...skill,
      name,
      id: String(skill?.id ?? name),
      enabled: skill?.enabled !== false && skill?.status !== "disabled",
      source: "builtin",
      builtin: true,
      description: skill?.description ?? skill?.summary ?? "Built-in skill",
    });
  }
  return out;
}

function pluginCard(plugin: any, index: number): string {
  const name = String(plugin.name ?? `plugin-${index}`);
  const id = String(plugin.id ?? plugin.name ?? `plugin-${index}`);
  const enabled = Boolean(plugin.enabled);
  const builtin = Boolean(plugin.builtin || plugin.source === "builtin");
  const hasCommands = Array.isArray(plugin.commands) && plugin.commands.length > 0;
  const description = String(plugin.description ?? plugin.summary ?? (builtin ? "Built-in extension" : "Cordis plugin"));
  const statusLabel = enabled ? t("plugins.statusEnabled") : t("plugins.statusDisabled");
  return `<div class="plugin-card" data-plugin-name="${escapeHtml(name)}" data-plugin-id="${escapeHtml(id)}">
    <div class="plugin-card-head">
      <div class="plugin-card-title">
        <strong>${escapeHtml(name)}</strong>
        <span class="meta">${escapeHtml(description)}</span>
      </div>
      <div class="plugin-card-badges">
        <span class="badge ${builtin ? "" : "ready"}">${escapeHtml(builtin ? t("plugins.builtinBadge") : t("plugins.customBadge"))}</span>
        <span class="badge ${enabled ? "ready" : ""}">${escapeHtml(statusLabel)}</span>
      </div>
    </div>
    <div class="plugin-card-actions">
      <button type="button" class="ghost-button small" data-plugin-toggle data-plugin-name="${escapeHtml(name)}" data-enabled="${enabled ? "1" : "0"}" ${MIN}>${escapeHtml(enabled ? t("cordis.disable") : t("cordis.enable"))}</button>
      ${!builtin ? `<button type="button" class="ghost-button small" data-plugin-reload data-plugin-name="${escapeHtml(name)}" ${MIN}>${escapeHtml(t("plugins.reload"))}</button>` : ""}
      ${hasCommands ? `<button type="button" class="ghost-button small" data-plugin-execute data-plugin-name="${escapeHtml(name)}" ${MIN}>${escapeHtml(t("plugins.runCommand"))}</button>` : ""}
      ${!builtin ? `<button type="button" class="ghost-button small danger" data-plugin-delete data-plugin-name="${escapeHtml(name)}" ${MIN}>${escapeHtml(t("common.delete"))}</button>` : ""}
    </div>
  </div>`;
}

export function renderPluginsManagerMarkup(state: UiState): string {
  const s = state as any;
  const runtime = s.pluginsRuntime ?? {};
  const snapshot = runtime.snapshot ?? runtime;
  const commands = numericCount(snapshot.commands ?? runtime.commands);
  const tools = numericCount(snapshot.tools ?? runtime.tools);
  const services = numericCount(snapshot.services ?? runtime.services);
  const plugins = normalizePlugins(state);

  return `<div class="plugins-manager">
    <div class="settings-row plugins-page-header">
      <div>
        <div class="section-title"><span>${escapeHtml(t("settings.tab.plugins"))}</span></div>
        <p class="hint">${escapeHtml(t("plugins.managerDesc"))}</p>
      </div>
      <div class="row-actions">
        <button type="button" class="ghost-button" data-action="open-raw-config" data-config-kind="plugins" ${MIN}>${escapeHtml(t("mcp.openRawConfig"))}</button>
      </div>
    </div>
    <div class="plugin-stats">
      <span class="plugin-stat">${escapeHtml(t("plugins.statsPlugins"))}: ${plugins.length}</span>
      <span class="plugin-stat">${escapeHtml(t("plugins.statsCommands"))}: ${commands}</span>
      <span class="plugin-stat">${escapeHtml(t("plugins.statsTools"))}: ${tools}</span>
      <span class="plugin-stat">${escapeHtml(t("plugins.statsServices"))}: ${services}</span>
    </div>
    <form id="plugin-create-form" class="plugin-create-form">
      <input type="text" name="name" placeholder="${escapeHtml(t("plugins.namePlaceholder"))}" ${MIN}>
      <select name="template" ${MIN}>
        <option value="statusline">statusline</option>
        <option value="middleware">middleware</option>
        <option value="tool">tool</option>
      </select>
      <button type="submit" ${MIN}>${escapeHtml(t("plugins.createButton"))}</button>
    </form>
    <div class="plugin-list">
      ${plugins.map((plugin, index) => pluginCard(plugin, index)).join("") || `<div class="empty">${escapeHtml(t("plugins.emptyList"))}</div>`}
    </div>
  </div>`;
}

export function renderPluginsPage(state: UiState): string {
  return `<div class="settings-page plugins-page">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(t("settings.tab.plugins"))}</h2>
        <p class="hint">${escapeHtml(t("plugins.pageDesc"))}</p>
      </div>
    </div>
    ${renderPluginsManagerMarkup(state)}
  </div>`;
}
