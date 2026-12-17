// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import type { UiState } from "../state/types";

type WizardPreset = { baseUrl: string; wire: string; authMode?: string; category?: "popular" | "local" | "cloud" | "custom" };

const PRESETS: Record<string, WizardPreset> = {
  openai: { baseUrl: "https://api.openai.com/v1", wire: "openai_responses", authMode: "api_key", category: "popular" },
  anthropic: { baseUrl: "https://api.anthropic.com/v1", wire: "anthropic_messages", authMode: "api_key", category: "popular" },
  gemini: { baseUrl: "https://generativelanguage.googleapis.com/v1beta", wire: "gemini_native", authMode: "api_key", category: "popular" },
  openrouter: { baseUrl: "https://openrouter.ai/api/v1", wire: "openai_chat", authMode: "api_key", category: "popular" },
  deepseek: { baseUrl: "https://api.deepseek.com/v1", wire: "openai_chat", authMode: "api_key", category: "popular" },
  xai: { baseUrl: "https://api.x.ai/v1", wire: "openai_chat", authMode: "api_key", category: "popular" },
  mistral: { baseUrl: "https://api.mistral.ai/v1", wire: "openai_chat", authMode: "api_key", category: "popular" },
  groq: { baseUrl: "https://api.groq.com/openai/v1", wire: "openai_chat", authMode: "api_key", category: "popular" },
  ollama: { baseUrl: "http://localhost:11434/v1", wire: "ollama", authMode: "local", category: "local" },
  custom: { baseUrl: "", wire: "openai_chat", authMode: "api_key", category: "custom" },
};

const WIRES = ["openai_chat", "openai_responses", "anthropic_messages", "gemini_native", "bedrock", "vertex", "azure", "ollama"];
const ROTATIONS = ["round_robin", "priority_failover", "least_used"];
const MIN = 'style="min-height:28px;"';

type CatalogEntry = {
  id: string;
  name: string;
  baseUrl: string;
  wire: string;
  authMode: string;
  category: "popular" | "local" | "cloud" | "custom";
};

function normalizeWire(wire: unknown): string {
  const raw = String(wire ?? "").trim();
  if (!raw) return "openai_chat";
  if (raw === "anthropic") return "anthropic_messages";
  if (raw === "gemini") return "gemini_native";
  return raw;
}

function normalizeAuthMode(value: unknown, wire: string): string {
  const raw = String(value ?? "").trim().toLowerCase();
  if (raw === "oauth") return "OAuth";
  if (raw === "local") return "Local";
  if (raw === "cloud_iam" || raw === "iam" || raw === "cloud") return "Cloud IAM";
  if (raw === "api_key" || raw === "apikey" || raw === "bearer") return "API Key";
  if (wire === "ollama") return "Local";
  if (wire === "bedrock" || wire === "vertex") return "Cloud IAM";
  return "API Key";
}

function categoryRank(cat: CatalogEntry["category"]): number {
  if (cat === "popular") return 0;
  if (cat === "local") return 1;
  if (cat === "cloud") return 2;
  return 3;
}

function toCatalogEntry(raw: any): CatalogEntry | null {
  if (!raw || typeof raw !== "object") return null;
  const id = String(raw.id ?? raw.provider ?? raw.name ?? "").trim();
  if (!id) return null;
  const wire = normalizeWire(raw.wire ?? raw.protocol ?? raw.api ?? "openai_chat");
  const authMode = normalizeAuthMode(raw.auth_mode ?? raw.auth ?? raw.authMode, wire);
  const catRaw = String(raw.category ?? raw.kind ?? raw.tier ?? "").toLowerCase();
  let category: CatalogEntry["category"] = "cloud";
  if (catRaw.includes("popular")) category = "popular";
  else if (catRaw.includes("local") || wire === "ollama") category = "local";
  else if (catRaw.includes("custom")) category = "custom";
  else if (catRaw.includes("cloud") || wire === "bedrock" || wire === "vertex" || wire === "azure") category = "cloud";
  return {
    id,
    name: String(raw.name ?? raw.display_name ?? id),
    baseUrl: String(raw.base_url ?? raw.baseUrl ?? raw.url ?? ""),
    wire,
    authMode,
    category,
  };
}

function catalogFromState(state: UiState): CatalogEntry[] {
  const s = state as any;
  const raw = Array.isArray(s.providerCatalog) ? s.providerCatalog : [];
  const entries: CatalogEntry[] = [];
  const seen = new Set<string>();
  // Popular presets pinned first.
  for (const [id, preset] of Object.entries(PRESETS)) {
    if (id === "custom") continue;
    seen.add(id);
    entries.push({
      id,
      name: id,
      baseUrl: preset.baseUrl,
      wire: normalizeWire(preset.wire),
      authMode: normalizeAuthMode(preset.authMode, preset.wire),
      category: preset.category ?? "popular",
    });
  }
  for (const item of raw) {
    const entry = toCatalogEntry(item);
    if (!entry || seen.has(entry.id)) continue;
    // Don't let catalog demote known populars/local.
    if (PRESETS[entry.id]) continue;
    seen.add(entry.id);
    entries.push(entry);
  }
  // Ensure custom exists last.
  if (!seen.has("custom")) {
    entries.push({ id: "custom", name: "custom", baseUrl: "", wire: "openai_chat", authMode: "API Key", category: "custom" });
  }
  entries.sort((a, b) => {
    const ra = categoryRank(a.category);
    const rb = categoryRank(b.category);
    if (ra !== rb) return ra - rb;
    return a.name.localeCompare(b.name);
  });
  return entries;
}

function authBadge(mode: string): string {
  const m = normalizeAuthMode(mode, "");
  const cls = m === "OAuth" ? "oauth" : m === "Local" ? "local" : m === "Cloud IAM" ? "cloud" : "api-key";
  return `<span class="badge auth-badge auth-${cls}">${escapeHtml(m)}</span>`;
}

function wireBadge(wire: string): string {
  return `<span class="badge wire-badge">${escapeHtml(normalizeWire(wire))}</span>`;
}

function presetButtons(active: string, customIds: string[], catalog: CatalogEntry[], filter: string): string {
  const q = filter.trim().toLowerCase();
  const filtered = catalog.filter((entry) => {
    if (!q) return true;
    const hay = `${entry.id} ${entry.name} ${entry.wire} ${entry.authMode} ${entry.category}`.toLowerCase();
    return hay.includes(q);
  });
  // Include custom/managed provider ids not in catalog.
  for (const id of customIds) {
    if (filtered.some((e) => e.id === id) || catalog.some((e) => e.id === id)) continue;
    if (q && !id.toLowerCase().includes(q)) continue;
    filtered.push({ id, name: id, baseUrl: "", wire: "openai_chat", authMode: "API Key", category: "custom" });
  }
  // Ensure active is visible.
  if (active && !filtered.some((e) => e.id === active)) {
    const fromCatalog = catalog.find((e) => e.id === active);
    filtered.unshift(fromCatalog ?? { id: active, name: active, baseUrl: "", wire: "openai_chat", authMode: "API Key", category: "custom" });
  }

  const groups: Array<{ key: CatalogEntry["category"]; label: string; items: CatalogEntry[] }> = [
    { key: "popular", label: "Popular", items: [] },
    { key: "local", label: "Local", items: [] },
    { key: "cloud", label: "Cloud", items: [] },
    { key: "custom", label: "Custom", items: [] },
  ];
  for (const entry of filtered) {
    const g = groups.find((x) => x.key === entry.category) ?? groups[3];
    g.items.push(entry);
  }

  return groups
    .filter((g) => g.items.length > 0)
    .map((g) => {
      const items = g.items
        .map((entry) => {
          const isActive = entry.id === active;
          return `<button type="button" class="ghost-button small wizard-preset provider-catalog-item ${isActive ? "active" : ""}" data-wizard-preset="${escapeHtml(entry.id)}" data-provider-catalog-id="${escapeHtml(entry.id)}" data-provider-wire="${escapeHtml(entry.wire)}" data-provider-base-url="${escapeHtml(entry.baseUrl)}" data-provider-auth="${escapeHtml(entry.authMode)}" title="${escapeHtml(entry.name)}" ${MIN}>
            <span class="provider-catalog-name">${escapeHtml(entry.name)}</span>
            ${wireBadge(entry.wire)}
            ${authBadge(entry.authMode)}
          </button>`;
        })
        .join("");
      return `<div class="provider-catalog-group" data-provider-group="${g.key}">
        <div class="section-title"><span>${escapeHtml(g.label)}</span><span class="hint">${g.items.length}</span></div>
        <div class="wizard-presets provider-catalog-list">${items}</div>
      </div>`;
    })
    .join("");
}

function wireOptions(active: string): string {
  const current = normalizeWire(active);
  const wires = WIRES.includes(current) ? WIRES : [current, ...WIRES];
  return wires.map(
    (wire) => `<option value="${escapeHtml(wire)}" ${wire === current ? "selected" : ""}>${escapeHtml(wire)}</option>`,
  ).join("");
}

function rotationOptions(active: string): string {
  return ROTATIONS.map(
    (rotation) =>
      `<option value="${rotation}" ${rotation === active ? "selected" : ""}>${rotation}</option>`,
  ).join("");
}

function keyRow(key: any, index: number, providerId: string): string {
  const id = String(key?.id ?? `new-${index}`);
  const name = escapeHtml(String(key?.name ?? ""));
  const preview = escapeHtml(String(key?.masked_preview ?? "tk-example"));
  const priority = Number.isFinite(Number(key?.priority)) ? Number(key?.priority) : 0;
  const weight = Number.isFinite(Number(key?.weight)) ? Number(key?.weight) : 1;
  const enabled = key?.enabled !== false;
  const pid = escapeHtml(providerId);
  const eid = escapeHtml(id);
  return `<tr class="wizard-key-row" data-key-id="${eid}">
    <td><input type="text" data-wizard-key-name value="${name}" placeholder="${escapeHtml(t("wizard.keyNamePlaceholder"))}" ${MIN}></td>
    <td><input type="password" data-wizard-key-secret placeholder="${preview}" value="" ${MIN}></td>
    <td><input type="number" data-wizard-key-priority value="${priority}" ${MIN}></td>
    <td><input type="number" data-wizard-key-weight value="${weight}" ${MIN}></td>
    <td><button type="button" data-wizard-toggle-key data-provider-id="${pid}" data-key-id="${eid}" ${MIN}>${escapeHtml(enabled ? t("common.disable") : t("common.enable"))}</button></td>
    <td><button type="button" data-wizard-test-key data-provider-id="${pid}" data-key-id="${eid}" ${MIN}>${escapeHtml(t("wizard.testKey"))}</button></td>
    <td><button type="button" data-wizard-delete-key data-provider-id="${pid}" data-key-id="${eid}" ${MIN}>${escapeHtml(t("common.delete"))}</button></td>
  </tr>`;
}

function addKeyRow(providerId: string): string {
  const pid = escapeHtml(providerId);
  return `<tr class="wizard-key-row wizard-add-key-row" data-provider-id="${pid}">
    <td><input type="text" data-wizard-new-key-name placeholder="${escapeHtml(t("wizard.keyNamePlaceholder"))}" ${MIN}></td>
    <td><input type="password" data-wizard-new-key-secret placeholder="tk-example" value="" ${MIN}></td>
    <td><input type="number" data-wizard-new-key-priority value="1" ${MIN}></td>
    <td><input type="number" data-wizard-new-key-weight value="1" ${MIN}></td>
    <td colspan="3"><button type="button" data-wizard-add-key data-provider-id="${pid}" ${MIN}>${escapeHtml(t("wizard.addKey"))}</button></td>
  </tr>`;
}

export function renderProviderWizardModal(state: UiState, selectedProviderId?: string): string {
  const s = state as any;
  const providers: any[] = Array.isArray(s.providers) ? s.providers : [];
  const catalog = catalogFromState(state);
  const defaultSelected =
    providers.find((p) => Array.isArray(p?.keys) && p.keys.length > 0 && p.source === "custom")?.id ??
    providers.find((p) => Array.isArray(p?.keys) && p.keys.length > 0)?.id ??
    providers[0]?.id ??
    catalog.find((e) => e.category === "popular")?.id ??
    "openai";
  const pid = String(selectedProviderId ?? s.selectedProviderId ?? defaultSelected);
  const customIds = providers.filter((p) => p?.source === "custom" && p?.id).map((p) => String(p.id));
  const provider = providers.find((candidate) => String(candidate?.id) === pid) ?? ({} as any);
  const catalogEntry = catalog.find((entry) => entry.id === pid);

  const source = String(provider.source ?? "");
  const presetKey = Object.prototype.hasOwnProperty.call(PRESETS, pid)
    ? pid
    : Object.prototype.hasOwnProperty.call(PRESETS, source)
      ? source
      : "custom";
  const preset = PRESETS[presetKey];
  const baseUrl = String(provider.base_url ?? catalogEntry?.baseUrl ?? preset?.baseUrl ?? "");
  const wire = normalizeWire(provider.wire ?? catalogEntry?.wire ?? preset?.wire ?? "openai_chat");
  const authMode = normalizeAuthMode(provider.auth_mode ?? provider.auth ?? catalogEntry?.authMode ?? preset?.authMode, wire);
  const rotation = ROTATIONS.includes(String(provider.rotation))
    ? String(provider.rotation)
    : "round_robin";
  const cooldown =
    Number.isFinite(Number(provider.cooldown_base_secs)) && Number(provider.cooldown_base_secs) > 0
      ? Number(provider.cooldown_base_secs)
      : 60;
  const apiKeyEnv = String(provider.api_key_env ?? "");
  const keys: any[] = Array.isArray(provider.keys) ? provider.keys : [];
  const scope = provider.workspace_cwd ? "workspace" : "global";
  const pidHtml = escapeHtml(pid);
  const name = escapeHtml(String(provider.name ?? provider.id ?? catalogEntry?.name ?? pid));
  const modelsValue = escapeHtml((Array.isArray(provider.chat_models) ? provider.chat_models : []).join(", "));
  const filter = String(s.providerCatalogFilter ?? s.provider_catalog_filter ?? "");

  return `<div class="provider-wizard" data-provider-id="${pidHtml}">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(t("wizard.title"))}</h2>
        <p class="hint">${escapeHtml(t("wizard.subtitle"))}</p>
      </div>
      <button type="button" class="icon-button" data-close-modal="1" data-wizard-close aria-label="${escapeHtml(t("common.close"))}" ${MIN}>×</button>
    </div>
    <div class="modal-body">
      <section class="wizard-section provider-catalog">
        <div class="settings-row">
          <h3><label for="wizard-catalog-search">${escapeHtml(t("wizard.preset"))}</label></h3>
          <div class="provider-auth-badges">
            ${authBadge("api_key")}
            ${authBadge("oauth")}
            ${authBadge("local")}
            ${authBadge("cloud_iam")}
          </div>
        </div>
        <input id="wizard-catalog-search" type="search" data-provider-catalog-search aria-label="${escapeHtml(t("wizard.searchProviders", { count: catalog.length }))}" placeholder="${escapeHtml(t("wizard.searchProviders", { count: catalog.length }))}" value="${escapeHtml(filter)}" ${MIN}>
        <div class="provider-catalog-groups" data-provider-catalog>${presetButtons(pid, customIds, catalog, filter)}</div>
      </section>
      <section class="wizard-section">
        <label for="wizard-provider-name">${escapeHtml(t("wizard.name"))}</label>
        <input id="wizard-provider-name" type="text" data-wizard-provider-name value="${name}" ${MIN}>
      </section>
      <section class="wizard-section">
        <label for="wizard-base-url">${escapeHtml(t("wizard.baseUrl"))}</label>
        <input id="wizard-base-url" type="text" data-wizard-base-url value="${escapeHtml(baseUrl)}" ${MIN}>
      </section>
      <section class="wizard-section">
        <label for="wizard-wire">${escapeHtml(t("wizard.wire"))}</label>
        <select id="wizard-wire" data-wizard-wire ${MIN}>${wireOptions(wire)}</select>
        <div class="hint">Supports OpenAI Chat/Responses, Anthropic Messages, Gemini Native, Bedrock, Vertex, Azure, and Ollama.</div>
      </section>
      <section class="wizard-section">
        <label>${escapeHtml(t("wizard.authMode"))}</label>
        <div class="provider-auth-current">${authBadge(authMode)} <span class="hint">${escapeHtml(authMode)}</span></div>
      </section>
      <section class="wizard-section">
        <label for="wizard-api-key-env">${escapeHtml(t("wizard.apiKeyEnv"))}</label>
        <input id="wizard-api-key-env" type="text" data-wizard-api-key-env value="${escapeHtml(apiKeyEnv)}" placeholder="FCODE_API_KEY" ${MIN}>
      </section>
      <section class="wizard-section">
        <label for="wizard-models">${escapeHtml(t("catalog.title"))}</label>
        <input id="wizard-models" type="text" data-wizard-models value="${modelsValue}" placeholder="model-id-1, model-id-2" ${MIN}>
      </section>
      <section class="wizard-section wizard-keys">
        <h3>${t("wizard.multiKey")}</h3>
        <p class="hint">Add multiple keys with priority/weight for safe rotation and failover.</p>
        <table class="wizard-key-table">
          <thead><tr><th>${escapeHtml(t("common.name"))}</th><th>${escapeHtml(t("wizard.keySecret"))}</th><th>${escapeHtml(t("wizard.keyPriority"))}</th><th>${escapeHtml(t("wizard.keyWeight"))}</th><th>${escapeHtml(t("wizard.keyEnabled"))}</th><th>${escapeHtml(t("wizard.keyTest"))}</th><th>${escapeHtml(t("common.remove"))}</th></tr></thead>
          <tbody>
            ${keys.map((key, index) => keyRow(key, index, pid)).join("")}
            ${addKeyRow(pid)}
          </tbody>
        </table>
      </section>
      <section class="wizard-section">
        <label for="wizard-rotation">${escapeHtml(t("wizard.rotation"))}</label>
        <select id="wizard-rotation" data-wizard-rotation ${MIN}>${rotationOptions(rotation)}</select>
      </section>
      <section class="wizard-section">
        <label for="wizard-cooldown">${escapeHtml(t("wizard.cooldown"))}</label>
        <input id="wizard-cooldown" type="number" data-wizard-cooldown value="${cooldown}" min="0" ${MIN}>
      </section>
      <section class="wizard-section">
        <h3>${t("wizard.scope")}</h3>
        <label><input type="radio" name="wizard-scope" data-wizard-scope value="global" ${scope === "global" ? "checked" : ""} ${MIN}> ${escapeHtml(t("wizard.scopeGlobal"))}</label>
        <label><input type="radio" name="wizard-scope" data-wizard-scope value="workspace" ${scope === "workspace" ? "checked" : ""} ${MIN}> ${escapeHtml(t("wizard.scopeWorkspace"))}</label>
        <p class="wizard-scope-notice">${escapeHtml(t("wizard.scopeNotice", { path: scope === "workspace" ? "workspaces.toml" : "~/.config/fcode" }))}</p>
      </section>
    </div>
    <div class="modal-actions">
      <button type="button" class="ghost-button" data-wizard-discover ${MIN}>${t("wizard.discover")}</button>
      <button type="button" class="primary-button" data-wizard-save ${MIN}>${t("wizard.save")}</button>
    </div>
  </div>`;
}
