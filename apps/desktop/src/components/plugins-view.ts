// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import type { UiState } from "../state/types";

const MIN = "";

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
    const manifest = plugin?.manifest ?? {};
    const name = String(plugin?.name ?? plugin?.id ?? manifest?.name ?? "").trim();
    if (!name || seen.has(name)) continue;
    // Built-in /swarm belongs to Skills, never to the plugin list.
    if (plugin?.builtin && (name === "swarm" || plugin?.command === "/swarm")) continue;
    seen.add(name);
    const enabled = plugin?.enabled !== undefined ? Boolean(plugin.enabled) : plugin?.status !== "disabled";
    const capabilities = [
      ...asArray(manifest?.capabilities),
      ...asArray(plugin?.capabilities),
      ...asArray(plugin?.permissions),
    ].map(String);
    out.push({
      ...plugin,
      name,
      id: String(plugin?.id ?? name),
      version: String(plugin?.version ?? manifest?.version ?? ""),
      description: String(plugin?.description ?? manifest?.description ?? ""),
      commands: asArray(plugin?.commands ?? manifest?.commands),
      capabilities: [...new Set(capabilities)],
      path: String(plugin?.path ?? ""),
      scope: String(plugin?.scope ?? "user"),
      enabled,
      reason: String(plugin?.reason ?? ""),
      source: String(plugin?.source ?? plugin?.scope ?? "plugin"),
      builtin: Boolean(plugin?.builtin),
      manifest,
    });
  }
  return out;
}

function normalizeSkills(state: UiState): any[] {
  const s = state as any;
  const raw = [
    ...asArray(s?.extensions?.skills),
    ...asArray(s?.skills),
  ];
  const seen = new Set<string>();
  const out: any[] = [];
  for (const skill of raw) {
    const name = String(skill?.name ?? skill?.id ?? skill?.command ?? "").trim();
    if (!name || seen.has(name)) continue;
    seen.add(name);
    const builtin = Boolean(skill?.builtin || skill?.scope === "builtin");
    const scope = builtin ? "builtin" : String(skill?.scope ?? "workspace");
    out.push({
      ...skill,
      name,
      builtin,
      scope,
      enabled: skill?.enabled !== undefined ? Boolean(skill.enabled) : true,
      description: String(skill?.description ?? skill?.summary ?? ""),
      command: skill?.command ? String(skill.command) : "",
      path: String(skill?.path ?? ""),
    });
  }
  return out;
}

function sourceLabel(item: any): string {
  if (item.builtin || item.scope === "builtin") return t("plugins.sourceBuiltin");
  if (item.scope === "workspace") return t("plugins.sourceWorkspace");
  return t("plugins.sourceGlobal");
}

function scopeLabel(value: string): string {
  if (value === "workspace") return t("plugins.sourceWorkspace");
  if (value === "builtin") return t("plugins.sourceBuiltin");
  return t("plugins.sourceGlobal");
}

function capabilityLabel(capability: string): string {
  const key = `plugins.permission.${capability}`;
  const translated = t(key);
  return translated && translated !== key ? translated : capability;
}

function pluginCard(plugin: any, index: number): string {
  const name = String(plugin.name ?? `plugin-${index}`);
  const id = String(plugin.id ?? name);
  const enabled = Boolean(plugin.enabled);
  const builtin = Boolean(plugin.builtin || plugin.scope === "builtin");
  const workspace = plugin.scope === "workspace";
  const hasCommands = plugin.commands.length > 0;
  const description = plugin.description || t("plugins.descriptionEmpty");
  const reason = String(plugin.reason ?? "");
  const statusLabel = enabled ? t("plugins.statusEnabled") : t("plugins.statusDisabled");
  const capabilities = plugin.capabilities.length > 0
    ? plugin.capabilities.map((cap: string) => `<span class="badge">${escapeHtml(capabilityLabel(cap))}</span>`).join("")
    : `<span class="hint">${escapeHtml(t("plugins.noPermissions"))}</span>`;
  return `<article class="plugin-card" data-plugin-name="${escapeHtml(name)}" data-plugin-id="${escapeHtml(id)}">
    <div class="plugin-card-head">
      <div class="plugin-card-title">
        <strong>${escapeHtml(name)}</strong>
        ${plugin.version ? `<span class="badge">v${escapeHtml(plugin.version)}</span>` : ""}
        <span class="badge">${escapeHtml(scopeLabel(String(plugin.scope ?? "user")))}</span>
        <span class="badge ${enabled ? "ready" : ""}">${escapeHtml(statusLabel)}</span>
      </div>
      <div class="plugin-card-actions">
        ${!workspace ? `<button type="button" class="ghost-button small" data-plugin-toggle data-plugin-name="${escapeHtml(name)}" data-enabled="${enabled ? "1" : "0"}" ${MIN}>${escapeHtml(enabled ? t("cordis.disable") : t("cordis.enable"))}</button>` : ""}
        ${!builtin && !workspace ? `<button type="button" class="ghost-button small" data-plugin-reload data-plugin-name="${escapeHtml(name)}" ${MIN}>${escapeHtml(t("plugins.reload"))}</button>` : ""}
        ${hasCommands && !workspace ? `<button type="button" class="ghost-button small" data-plugin-execute data-plugin-name="${escapeHtml(name)}" ${MIN}>${escapeHtml(t("plugins.runCommand"))}</button>` : ""}
        ${!builtin && !workspace ? `<button type="button" class="ghost-button small danger" data-plugin-delete data-plugin-name="${escapeHtml(name)}" ${MIN}>${escapeHtml(t("common.delete"))}</button>` : ""}
      </div>
    </div>
    <div class="meta">${escapeHtml(description)}</div>
    ${reason ? `<div class="meta plugin-reason">${escapeHtml(reason)}</div>` : ""}
    <div class="plugin-card-meta">
      <span class="plugin-meta-label">${escapeHtml(t("cordis.permissions"))}:</span>
      ${capabilities}
    </div>
    ${plugin.path ? `<div class="meta plugin-path" title="${escapeHtml(plugin.path)}">${escapeHtml(plugin.path)}</div>` : ""}
  </article>`;
}

function skillCard(skill: any): string {
  const name = String(skill.name);
  const enabled = Boolean(skill.enabled);
  return `<article class="plugin-card skill-card" data-skill-name="${escapeHtml(name)}" data-skill-source="${escapeHtml(skill.scope)}">
    <div class="plugin-card-head">
      <div class="plugin-card-title">
        <strong>${escapeHtml(name)}</strong>
        ${skill.command ? `<span class="badge">${escapeHtml(skill.command)}</span>` : ""}
        <span class="badge ${skill.builtin ? "" : "ready"}">${escapeHtml(sourceLabel(skill))}</span>
        <span class="badge ${enabled ? "ready" : ""}">${escapeHtml(enabled ? t("plugins.statusEnabled") : t("plugins.statusDisabled"))}</span>
      </div>
      <div class="plugin-card-actions">
        <button type="button" class="ghost-button small" data-skill-toggle data-skill-name="${escapeHtml(name)}" data-enabled="${enabled ? "1" : "0"}" ${MIN}>${escapeHtml(enabled ? t("cordis.disable") : t("cordis.enable"))}</button>
      </div>
    </div>
    <div class="meta">${escapeHtml(skill.description || t("skills.noDescription"))}</div>
    ${skill.path ? `<div class="meta plugin-path" title="${escapeHtml(skill.path)}">${escapeHtml(skill.path)}</div>` : ""}
  </article>`;
}

export function renderPluginsSection(state: UiState): string {
  const s = state as any;
  const runtime = s.pluginsRuntime ?? {};
  const snapshot = runtime.snapshot ?? runtime;
  const commands = numericCount(snapshot.commands ?? runtime.commands);
  const tools = numericCount(snapshot.tools ?? runtime.tools);
  const services = numericCount(snapshot.services ?? runtime.services);
  const plugins = normalizePlugins(state);
  const paths = s.extensions?.paths ?? {};
  return `<div class="plugins-manager" data-plugins-section="plugins">
    <div class="settings-row plugins-page-header">
      <div>
        <h2>${escapeHtml(t("plugins.sectionTitle"))}</h2>
        <p class="hint">${escapeHtml(t("plugins.managerDesc"))}</p>
      </div>
      <div class="row-actions">
        <button type="button" class="ghost-button" data-action="open-config-folder" data-config-kind="plugins" data-config-scope="workspace" ${MIN}>${escapeHtml(t("plugins.openWorkspaceFolder"))}</button>
        <button type="button" class="ghost-button" data-action="open-config-folder" data-config-kind="plugins" data-config-scope="global" ${MIN}>${escapeHtml(t("plugins.openFolder"))}</button>
        <button type="button" class="ghost-button" data-action="open-raw-config" data-config-kind="plugins" ${MIN}>${escapeHtml(t("mcp.openRawConfig"))}</button>
      </div>
    </div>
    <div class="plugin-stats">
      <span class="plugin-stat">${escapeHtml(t("plugins.statsPlugins"))}: ${plugins.length}</span>
      <span class="plugin-stat">${escapeHtml(t("plugins.statsCommands"))}: ${commands}</span>
      <span class="plugin-stat">${escapeHtml(t("plugins.statsTools"))}: ${tools}</span>
      <span class="plugin-stat">${escapeHtml(t("plugins.statsServices"))}: ${services}</span>
    </div>
    <div class="plugin-list">
      ${plugins.map((plugin, index) => pluginCard(plugin, index)).join("") || `<div class="empty">${escapeHtml(t("plugins.emptyList"))}</div>`}
    </div>
    <details class="mcp-advanced plugin-create-details" open>
      <summary>${escapeHtml(t("plugins.createTitle"))}</summary>
      <form id="plugin-create-form" class="plugin-create-form">
        <input type="text" name="name" placeholder="${escapeHtml(t("plugins.namePlaceholder"))}" ${MIN}>
        <select name="template" ${MIN}>
          <option value="statusline">statusline</option>
          <option value="middleware">middleware</option>
          <option value="tool">tool</option>
        </select>
        <button type="submit" ${MIN}>${escapeHtml(t("plugins.createButton"))}</button>
      </form>
    </details>
    ${paths.plugins_workspace ? `<p class="hint plugin-path-hint">${escapeHtml(t("plugins.workspacePath", { path: paths.plugins_workspace }))}</p>` : ""}
  </div>`;
}

export function renderSkillsSection(state: UiState): string {
  const s = state as any;
  const skills = normalizeSkills(state);
  const paths = s.extensions?.paths ?? {};
  return `<div class="plugins-manager skills-manager" data-plugins-section="skills">
    <div class="settings-row plugins-page-header">
      <div>
        <h2>${escapeHtml(t("skills.title"))}</h2>
        <p class="hint">${escapeHtml(t("skills.desc"))}</p>
      </div>
      <div class="row-actions">
        <button type="button" class="ghost-button" data-action="open-config-folder" data-config-kind="skills" data-config-scope="workspace" ${MIN}>${escapeHtml(t("plugins.openWorkspaceFolder"))}</button>
        <button type="button" class="ghost-button" data-action="open-config-folder" data-config-kind="skills" data-config-scope="global" ${MIN}>${escapeHtml(t("skills.openFolder"))}</button>
      </div>
    </div>
    <div class="plugin-list">
      ${skills.map((skill) => skillCard(skill)).join("") || `<div class="empty">${escapeHtml(t("skills.empty"))}</div>`}
    </div>
    <details class="mcp-advanced skill-create-details">
      <summary>${escapeHtml(t("skills.add"))}</summary>
      <form id="skill-create-form" class="plugin-create-form skill-create-form">
        <input type="text" name="name" maxlength="48" placeholder="${escapeHtml(t("skills.namePlaceholder"))}" required ${MIN}>
        <input type="text" name="description" placeholder="${escapeHtml(t("skills.descriptionPlaceholder"))}" ${MIN}>
        <select name="scope" ${MIN}>
          <option value="workspace">${escapeHtml(t("skills.scopeWorkspace"))}</option>
          <option value="global">${escapeHtml(t("skills.scopeGlobal"))}</option>
        </select>
        <button type="submit" ${MIN}>${escapeHtml(t("skills.add"))}</button>
      </form>
    </details>
    ${paths.skills_workspace || paths.skills_global ? `<p class="hint plugin-path-hint">${escapeHtml(t("skills.pathsHint", { workspace: paths.skills_workspace ?? ".fcode/skills", global: paths.skills_global ?? "~/.config/fcode/skills" }))}</p>` : ""}
  </div>`;
}

export function renderPluginsManagerMarkup(
  state: UiState,
  initialTab?: "plugins" | "skills",
): string {
  const s = state as any;
  const tab = initialTab ?? (s.pluginsTab === "skills" ? "skills" : "plugins");
  const tabButton = (id: "plugins" | "skills", label: string) =>
    `<button type="button" class="mcp-tab ${tab === id ? "active" : ""}" role="tab" aria-selected="${tab === id ? "true" : "false"}" data-plugins-tab="${id}" ${MIN}>${escapeHtml(label)}</button>`;
  return `<div class="plugins-manager" data-plugin-manager>
    <div class="extensions-tabs" role="tablist" aria-label="${escapeHtml(t("nav.pluginsSkills"))}">
      ${tabButton("plugins", t("plugins.tabPlugins"))}
      ${tabButton("skills", t("plugins.tabSkills"))}
    </div>
    <div class="extensions-pane">
      ${tab === "skills" ? renderSkillsSection(state) : renderPluginsSection(state)}
    </div>
  </div>`;
}

export function renderPluginsPage(state: UiState): string {
  const s = state as any;
  const tab = s.pluginsTab === "skills" ? "skills" : "plugins";
  return `<div class="settings-page plugins-page">
    <div class="plugins-page-top">
      <div>
        <h2>${escapeHtml(t("nav.pluginsSkills"))}</h2>
        <p class="hint">${escapeHtml(t("plugins.pageDesc"))}</p>
      </div>
    </div>
    <div class="extensions-tabs" role="tablist" aria-label="${escapeHtml(t("nav.pluginsSkills"))}">
      <button type="button" class="mcp-tab ${tab === "plugins" ? "active" : ""}" role="tab" aria-selected="${tab === "plugins" ? "true" : "false"}" data-plugins-tab="plugins" ${MIN}>${escapeHtml(t("plugins.tabPlugins"))}</button>
      <button type="button" class="mcp-tab ${tab === "skills" ? "active" : ""}" role="tab" aria-selected="${tab === "skills" ? "true" : "false"}" data-plugins-tab="skills" ${MIN}>${escapeHtml(t("plugins.tabSkills"))}</button>
    </div>
    ${tab === "skills" ? renderSkillsSection(state) : renderPluginsSection(state)}
  </div>`;
}
