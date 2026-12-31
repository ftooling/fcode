// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import type { UiState } from "../state/types";

type WizardPreset = { name?: string; baseUrl: string; wire: string; authMode?: string; apiKeyEnv?: string; category?: "popular" | "local" | "cloud" | "custom"; local?: boolean };

const PRESETS: Record<string, WizardPreset> = {
  openai: { name: "OpenAI", baseUrl: "https://api.openai.com/v1", wire: "openai_responses", authMode: "api_key", category: "popular" },
  anthropic: { name: "Anthropic", baseUrl: "https://api.anthropic.com/v1", wire: "anthropic_messages", authMode: "api_key", category: "popular" },
  gemini: { name: "Google AI Studio", baseUrl: "https://generativelanguage.googleapis.com/v1beta", wire: "gemini_native", authMode: "api_key", category: "popular" },
  "google-vertex": { name: "Google Vertex AI", baseUrl: "https://aiplatform.googleapis.com", wire: "vertex", authMode: "adc", category: "popular" },
  openrouter: { name: "OpenRouter", baseUrl: "https://openrouter.ai/api/v1", wire: "openai_chat", authMode: "api_key", category: "popular" },
  deepseek: { name: "DeepSeek", baseUrl: "https://api.deepseek.com/v1", wire: "openai_chat", authMode: "api_key", category: "popular" },
  xai: { name: "xAI", baseUrl: "https://api.x.ai/v1", wire: "openai_chat", authMode: "api_key", category: "popular" },
  mistral: { name: "Mistral AI", baseUrl: "https://api.mistral.ai/v1", wire: "openai_chat", authMode: "api_key", category: "popular" },
  groq: { name: "Groq", baseUrl: "https://api.groq.com/openai/v1", wire: "openai_chat", authMode: "api_key", category: "popular" },
  ollama: { name: "Ollama", baseUrl: "http://localhost:11434/v1", wire: "ollama", authMode: "local", category: "local", local: true },
  lmstudio: { name: "LM Studio", baseUrl: "http://localhost:1234/v1", wire: "openai_chat", authMode: "local", category: "local", local: true },
  llamacpp: { name: "llama.cpp", baseUrl: "http://localhost:8080/v1", wire: "openai_chat", authMode: "local", category: "local", local: true },
  vllm: { name: "vLLM", baseUrl: "http://localhost:8000/v1", wire: "openai_chat", authMode: "local", category: "local", local: true },
  custom: { name: "Custom / Manual", baseUrl: "", wire: "openai_chat", authMode: "api_key", category: "custom" },
};

const WIRES = ["openai_chat", "openai_responses", "anthropic_messages", "gemini_native", "vertex", "ollama"];
const ROTATIONS = ["round_robin", "priority_failover", "least_used"];
const MIN = "";

// Same-company entries get distinct user-facing names; the wire and API
// details stay in the edit view.
const DISPLAY_NAMES: Record<string, string> = {
  gemini: "Google AI Studio",
  "google-vertex": "Google Vertex AI",
  "google-vertex-anthropic": "Vertex AI (Anthropic)",
};

type CatalogEntry = {
  id: string;
  name: string;
  baseUrl: string;
  wire: string;
  authMode: string;
  category: "popular" | "local" | "cloud" | "custom";
  supported: boolean;
  unsupportedReason?: string;
  local: boolean;
  models: string[];
  detected: boolean;
  apiKeyEnv: string;
};

function normalizeWire(wire: unknown): string {
  const raw = String(wire ?? "").trim();
  if (!raw) return "openai_chat";
  if (raw === "anthropic") return "anthropic_messages";
  if (raw === "gemini" || raw === "gemini_generate_content") return "gemini_native";
  return raw;
}

function normalizeAuthMode(value: unknown, wire: string): string {
  const raw = Array.isArray(value) ? String(value[0] ?? "").trim().toLowerCase() : String(value ?? "").trim().toLowerCase();
  if (raw.includes("oauth")) return "OAuth";
  if (raw.includes("adc") || raw.includes("cloud") || raw.includes("iam")) return "ADC / Cloud IAM";
  if (raw.includes("local")) return "Local";
  if (raw.includes("api_key") || raw.includes("apikey") || raw.includes("bearer") || raw.includes("api")) return "API Key";
  if (wire === "ollama") return "Local";
  if (wire === "vertex") return "ADC / Cloud IAM";
  return "API Key";
}

export function providerHint(mode: string, local: boolean): string {
  const normalized = normalizeAuthMode(mode, local ? "ollama" : "");
  if (local || normalized === "Local") return t("wizard.hintLocal");
  if (normalized === "OAuth" || normalized === "ADC / Cloud IAM") return t("wizard.hintSignIn");
  return t("wizard.hintApiKey");
}

function localizedUnsupportedReason(entry: CatalogEntry): string {
  const raw = String(entry.unsupportedReason ?? "").toLowerCase();
  if (raw.includes("bedrock")) return t("wizard.reasonBedrock");
  if (raw.includes("azure")) return t("wizard.reasonAzure");
  if (entry.id === "google-vertex-anthropic" || raw.includes("rawpredict")) return t("wizard.reasonVertexAnthropic");
  if (raw.includes("endpoint url")) return t("wizard.reasonNoEndpoint");
  return t("wizard.reasonGeneric");
}

function categoryRank(cat: CatalogEntry["category"]): number {
  if (cat === "popular") return 0;
  if (cat === "local") return 1;
  if (cat === "cloud") return 2;
  return 3;
}

function toCatalogEntry(raw: any, detectedLocal = false): CatalogEntry | null {
  if (!raw || typeof raw !== "object") return null;
  const id = String(raw.id ?? raw.provider ?? raw.name ?? "").trim();
  if (!id) return null;
  const wire = normalizeWire(raw.wire ?? raw.protocol ?? raw.api ?? "openai_chat");
  const authRaw = Array.isArray(raw.auth_modes) && raw.auth_modes.length > 0
    ? raw.auth_modes[0]
    : raw.auth_mode ?? raw.auth_kind ?? raw.auth ?? raw.authMode;
  const authMode = normalizeAuthMode(authRaw, wire);
  const catRaw = String(raw.category ?? raw.kind ?? raw.tier ?? "").toLowerCase();
  const supported = raw.supported !== false;
  const local = Boolean(raw.local) || detectedLocal || wire === "ollama";
  let category: CatalogEntry["category"] = "cloud";
  if (catRaw.includes("popular")) category = "popular";
  else if (catRaw.includes("local") || local) category = "local";
  else if (catRaw.includes("custom")) category = "custom";
  const baseName = String(raw.name ?? raw.display_name ?? id);
  return {
    id,
    // Own properties only: a provider id like `constructor` must not resolve
    // to the inherited Object prototype members.
    name: Object.prototype.hasOwnProperty.call(DISPLAY_NAMES, id) ? DISPLAY_NAMES[id] : baseName,
    baseUrl: String(raw.base_url ?? raw.baseUrl ?? raw.url ?? ""),
    wire,
    authMode,
    category,
    supported,
    unsupportedReason: raw.unsupported_reason ? String(raw.unsupported_reason) : undefined,
    local,
    models: Array.isArray(raw.models)
      ? raw.models.map((m: any) => String(typeof m === "string" ? m : m?.id ?? "")).filter(Boolean)
      : [],
    detected: detectedLocal,
    apiKeyEnv: String(raw.api_key_env ?? raw.env_var ?? raw.envVar ?? ""),
  };
}

function catalogFromState(state: UiState): CatalogEntry[] {
  const s = state as any;
  const raw = Array.isArray(s.providerCatalog) ? s.providerCatalog : [];
  const localRaw = Array.isArray(s.providerLocalServers) ? s.providerLocalServers : [];
  const entries: CatalogEntry[] = [];
  const seen = new Set<string>();
  // Local servers always come first.
  for (const item of localRaw) {
    const entry = toCatalogEntry(item, true);
    if (!entry) continue;
    entry.category = "local";
    entry.detected = true;
    if (!entry.name || entry.name === entry.id) entry.name = t("wizard.detectedSuffix", { id: entry.id });
    seen.add(entry.id);
    entries.push(entry);
  }
  const rawEntries: CatalogEntry[] = raw
    .map((item: any) => {
      const legacyGeminiAlias = item && typeof item === "object" && item.id === "google"
        && normalizeWire(item.wire ?? item.protocol ?? item.api) === "gemini_native";
      return toCatalogEntry(legacyGeminiAlias ? { ...item, id: "gemini" } : item);
    })
    .filter((entry: CatalogEntry | null): entry is CatalogEntry => Boolean(entry));
  const rawById = new Map<string, CatalogEntry>(
    rawEntries.map((entry: CatalogEntry) => [entry.id, entry] as const),
  );
  // Popular / built-in presets next, enriched with daemon models and auth metadata.
  for (const [id, preset] of Object.entries(PRESETS)) {
    if (id === "custom" || seen.has(id)) continue;
    const daemon = rawById.get(id);
    seen.add(id);
    entries.push({
      id,
      name: preset.name ?? id,
      baseUrl: preset.baseUrl || daemon?.baseUrl || "",
      wire: normalizeWire(preset.wire || daemon?.wire),
      authMode: normalizeAuthMode(preset.authMode ?? daemon?.authMode, preset.wire),
      category: preset.category ?? "popular",
      supported: daemon?.supported ?? true,
      unsupportedReason: daemon?.unsupportedReason,
      local: Boolean(preset.local),
      models: daemon?.models ?? [],
      detected: false,
      apiKeyEnv: daemon?.apiKeyEnv ?? preset.apiKeyEnv ?? "",
    });
  }
  for (const entry of rawEntries) {
    if (seen.has(entry.id)) continue;
    seen.add(entry.id);
    entries.push(entry);
  }
  for (const item of Array.isArray(s.providers) ? s.providers : []) {
    const entry = toCatalogEntry(item);
    if (!entry || seen.has(entry.id)) continue;
    // Managed entries without catalog tier are custom unless they are local
    // servers; vultr is a builtin that must not land in the Custom group.
    if (!item.tier && entry.category !== "local" && entry.id !== "vultr") {
      entry.category = "custom";
    }
    seen.add(entry.id);
    entries.push(entry);
  }
  if (!seen.has("custom")) {
    entries.push({ id: "custom", name: "Custom / Manual", baseUrl: "", wire: "openai_chat", authMode: "API Key", category: "custom", supported: true, local: false, models: [], detected: false, apiKeyEnv: "" });
  }
  entries.sort((a, b) => {
    if (a.detected !== b.detected) return a.detected ? -1 : 1;
    const ra = categoryRank(a.category);
    const rb = categoryRank(b.category);
    if (ra !== rb) return ra - rb;
    return a.name.localeCompare(b.name);
  });
  return entries;
}

export type ProviderDisplayMeta = { name: string; local: boolean; authMode: string };

/**
 * Display metadata for managed provider rows, keyed by provider id. The
 * daemon's `/api/v1/providers/manage` entries carry only ids, wires and
 * readiness, so views resolve human names, the local flag and the auth mode
 * from the same catalog and preset metadata the wizard uses. Custom providers
 * that match neither keep their id and wire-based defaults.
 */
export function providerDisplayMetaById(state: UiState): Map<string, ProviderDisplayMeta> {
  const byId = new Map<string, CatalogEntry>();
  for (const entry of catalogFromState(state)) {
    const existing = byId.get(entry.id);
    // Preset and catalog names win over detected-local placeholder names.
    if (!existing || (existing.detected && !entry.detected)) byId.set(entry.id, entry);
  }
  const out = new Map<string, ProviderDisplayMeta>();
  for (const [id, entry] of byId) {
    out.set(id, { name: entry.name, local: entry.local, authMode: entry.authMode });
  }
  return out;
}

function authBadge(mode: string): string {
  const m = normalizeAuthMode(mode, "");
  const cls = m === "OAuth" ? "oauth" : m === "Local" ? "local" : m === "ADC / Cloud IAM" ? "cloud" : "api-key";
  return `<span class="badge auth-badge auth-${cls}">${escapeHtml(m)}</span>`;
}

function wireBadge(wire: string): string {
  return `<span class="badge wire-badge">${escapeHtml(normalizeWire(wire))}</span>`;
}

function presetButtons(active: string, catalog: CatalogEntry[], filter: string): string {
  const q = filter.trim().toLowerCase();
  const filtered = catalog.filter((entry) => {
    if (!q) return true;
    const hay = `${entry.id} ${entry.name} ${entry.wire} ${entry.authMode} ${entry.category} ${entry.models.join(" ")}`.toLowerCase();
    return hay.includes(q);
  });
  if (filtered.length === 0) {
    return `<div class="empty" data-provider-catalog-empty>${escapeHtml(t("wizard.noMatches"))}</div>`;
  }
  const groups: Array<{ key: CatalogEntry["category"]; label: string; items: CatalogEntry[] }> = [
    { key: "local", label: t("wizard.localDetected"), items: [] },
    { key: "popular", label: t("wizard.groupPopular"), items: [] },
    { key: "cloud", label: t("wizard.groupCloud"), items: [] },
    { key: "custom", label: t("wizard.groupCustom"), items: [] },
  ];
  for (const entry of filtered) {
    const g = groups.find((x) => x.key === entry.category) ?? groups[3];
    g.items.push(entry);
  }
  return groups
    .filter((g) => g.items.length > 0)
    .map((g) => {
      const sorted = [...g.items].sort((a, b) => {
        const ua = a.supported ? 0 : 1;
        const ub = b.supported ? 0 : 1;
        if (ua !== ub) return ua - ub;
        return 0;
      });
      const items = sorted
        .map((entry) => {
          const isActive = entry.id === active;
          const unavailable = !entry.supported;
          const hint = providerHint(entry.authMode, entry.local);
          const title = unavailable
            ? `${entry.name} · ${localizedUnsupportedReason(entry)}`
            : `${entry.name} · ${hint}`;
          const status = unavailable
            ? `<span class="badge auth-badge auth-unsupported provider-catalog-state">${escapeHtml(t("wizard.unsupportedShort"))}</span>`
            : entry.detected
              ? `<span class="badge auth-badge auth-local provider-catalog-state">${escapeHtml(t("wizard.detected"))}</span>`
              : `<span class="provider-catalog-state provider-catalog-state-muted">${escapeHtml(t("wizard.available"))}</span>`;
          return `<button type="button" class="ghost-button small wizard-preset provider-catalog-item ${isActive ? "active" : ""} ${unavailable ? "unsupported" : ""}" data-wizard-preset="${escapeHtml(entry.id)}" data-provider-catalog-id="${escapeHtml(entry.id)}" data-provider-wire="${escapeHtml(entry.wire)}" data-provider-base-url="${escapeHtml(entry.baseUrl)}" data-provider-auth="${escapeHtml(entry.authMode)}" data-provider-supported="${unavailable ? "0" : "1"}" title="${escapeHtml(title)}" ${unavailable ? "disabled" : ""} ${MIN}>
            <span class="provider-catalog-name">${escapeHtml(entry.name)}</span>
            <span class="provider-catalog-hint">${escapeHtml(hint)}</span>
            ${status}
            ${unavailable ? `<small class="provider-catalog-reason">${escapeHtml(localizedUnsupportedReason(entry))}</small>` : ""}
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
  const label = name || id;
  return `<tr class="wizard-key-row" data-key-id="${eid}">
    <td><input type="text" data-wizard-key-name value="${name}" placeholder="${escapeHtml(t("wizard.keyNamePlaceholder"))}" aria-label="${escapeHtml(`${t("common.name")} ${label}`)}" ${MIN}></td>
    <td><input type="password" data-wizard-key-secret placeholder="${preview}" value="" aria-label="${escapeHtml(`${t("wizard.keySecret")} ${label}`)}" ${MIN}></td>
    <td><input type="number" data-wizard-key-priority value="${priority}" aria-label="${escapeHtml(`${t("wizard.keyPriority")} ${label}`)}" ${MIN}></td>
    <td><input type="number" data-wizard-key-weight value="${weight}" aria-label="${escapeHtml(`${t("wizard.keyWeight")} ${label}`)}" ${MIN}></td>
    <td><button type="button" data-wizard-toggle-key data-provider-id="${pid}" data-key-id="${eid}" data-key-enabled="${enabled ? "1" : "0"}" ${MIN}>${escapeHtml(enabled ? t("common.disable") : t("common.enable"))}</button></td>
    <td><button type="button" data-wizard-test-key data-provider-id="${pid}" data-key-id="${eid}" ${MIN}>${escapeHtml(t("wizard.testKey"))}</button></td>
    <td><button type="button" data-wizard-delete-key data-provider-id="${pid}" data-key-id="${eid}" ${MIN}>${escapeHtml(t("common.delete"))}</button></td>
  </tr>`;
}

function addKeyRow(providerId: string): string {
  const pid = escapeHtml(providerId);
  return `<tr class="wizard-key-row wizard-add-key-row" data-provider-id="${pid}">
    <td><input type="text" data-wizard-new-key-name placeholder="${escapeHtml(t("wizard.keyNamePlaceholder"))}" aria-label="${escapeHtml(t("wizard.keyNamePlaceholder"))}" ${MIN}></td>
    <td><input type="password" data-wizard-new-key-secret placeholder="tk-example" value="" aria-label="${escapeHtml(t("wizard.keySecret"))}" ${MIN}></td>
    <td><input type="number" data-wizard-new-key-priority value="1" aria-label="${escapeHtml(t("wizard.keyPriority"))}" ${MIN}></td>
    <td><input type="number" data-wizard-new-key-weight value="1" aria-label="${escapeHtml(t("wizard.keyWeight"))}" ${MIN}></td>
    <td colspan="3"><button type="button" data-wizard-add-key data-provider-id="${pid}" ${MIN}>${escapeHtml(t("wizard.addKey"))}</button></td>
  </tr>`;
}

function connectResultMarkup(result: any): string {
  if (!result || typeof result !== "object") return "";
  const ok = Boolean(result.ok);
  const skipped = Boolean(result.skipped);
  const message = result.requestError
    ? t("wizard.connectRequestFailed", { error: String(result.error ?? t("wizard.unknownError")) })
    : skipped
      ? t("wizard.testSkipped")
      : ok
        ? t("wizard.connectPassed", {
            models: Number(result.models_count ?? 0),
            ms: Number(result.latency_ms ?? 0),
          })
        : t("wizard.connectFailed", { error: String(result.error ?? t("wizard.unknownError")) });
  return `<div class="wizard-result ${ok ? "ok" : "error"}" data-wizard-result role="status">
    <strong>${escapeHtml(ok ? t("wizard.connectResultOk") : t("wizard.connectResultError"))}</strong>
    <span>${escapeHtml(message)}</span>
  </div>`;
}

export function renderProviderWizardModal(state: UiState, selectedProviderId?: string): string {
  const s = state as any;
  const providers: any[] = Array.isArray(s.providers) ? s.providers : [];
  const catalog = catalogFromState(state);
  const managed = Array.isArray(s.providerManage) ? (s.providerManage as any[]) : [];
  const step = Number(s.providerWizardStep ?? (selectedProviderId ? 2 : 1)) === 2 ? 2 : 1;
  const pid = String(s.providerWizardSelected ?? selectedProviderId ?? "").trim();
  const filter = String(s.providerCatalogFilter ?? s.provider_catalog_filter ?? "");
  const filterMarkup = `<input id="wizard-catalog-search" type="search" data-provider-catalog-search aria-label="${escapeHtml(t("wizard.searchProviders", { count: catalog.length }))}" placeholder="${escapeHtml(t("wizard.searchProviders", { count: catalog.length }))}" value="${escapeHtml(filter)}" ${MIN}>`;

  if (step === 1 || !pid) {
    return `<div class="provider-wizard" data-provider-id="" data-wizard-step="1">
      <div class="settings-row">
        <div>
          <h2>${escapeHtml(t("wizard.step1Title"))}</h2>
          <p class="hint">${escapeHtml(t("wizard.step1Subtitle"))}</p>
        </div>
        <button type="button" class="icon-button" data-close-modal="1" data-wizard-close aria-label="${escapeHtml(t("common.close"))}" ${MIN}>×</button>
      </div>
      <div class="modal-body">
        <section class="wizard-section provider-catalog">
          ${filterMarkup}
          <div class="provider-catalog-groups" data-provider-catalog>${presetButtons("", catalog, filter)}</div>
        </section>
        <div class="wizard-step-footer">
          <button type="button" class="ghost-button" data-wizard-custom ${MIN}>${escapeHtml(t("wizard.customProvider"))}</button>
        </div>
      </div>
    </div>`;
  }

  const provider = providers.find((candidate) => String(candidate?.id) === pid)
    ?? managed.find((candidate) => String(candidate?.id) === pid)
    ?? ({} as any);
  const catalogEntry = catalog.find((entry) => entry.id === pid);
  const source = String(provider.source ?? "");
  const presetKey = Object.prototype.hasOwnProperty.call(PRESETS, pid)
    ? pid
    : Object.prototype.hasOwnProperty.call(PRESETS, source)
      ? source
      : "custom";
  const preset = PRESETS[presetKey] ?? PRESETS.custom;
  const baseUrl = String(provider.base_url ?? catalogEntry?.baseUrl ?? preset?.baseUrl ?? "");
  const wire = normalizeWire(provider.wire ?? catalogEntry?.wire ?? preset?.wire ?? "openai_chat");
  const authMode = normalizeAuthMode(provider.auth_mode ?? provider.auth ?? catalogEntry?.authMode ?? preset?.authMode, wire);
  const rotation = ROTATIONS.includes(String(provider.rotation)) ? String(provider.rotation) : "round_robin";
  const cooldown = Number.isFinite(Number(provider.cooldown_base_secs)) && Number(provider.cooldown_base_secs) > 0
    ? Number(provider.cooldown_base_secs)
    : 60;
  const apiKeyEnv = String(provider.api_key_env ?? catalogEntry?.apiKeyEnv ?? preset?.apiKeyEnv ?? "");
  const keys: any[] = Array.isArray(provider.keys) ? provider.keys : [];
  const scope = provider.workspace_cwd ? "workspace" : "global";
  const pidHtml = escapeHtml(pid);
  // The managed entry carries only the id; prefer the catalog or preset
  // display name so "google-vertex" renders as "Google Vertex AI".
  const displayName = escapeHtml(String(provider.name ?? catalogEntry?.name ?? preset?.name ?? provider.id ?? pid));
  const modelsValue = escapeHtml((Array.isArray(provider.chat_models) ? provider.chat_models : catalogEntry?.models ?? []).join(", "));
  const isLocal = Boolean(catalogEntry?.local) || preset?.local || authMode === "Local";
  const isVertexOrAdc = wire === "vertex" || authMode === "ADC / Cloud IAM";
  const unsupported = catalogEntry && !catalogEntry.supported;
  const expanded = Boolean(s.providerWizardAdvanced);
  const connectResult = connectResultMarkup(s.providerConnectTest);

  const connectSection = unsupported && catalogEntry
    ? `<div class="wizard-result error" data-wizard-result role="alert">
        <strong>${escapeHtml(t("wizard.unsupported"))}</strong>
        <span>${escapeHtml(localizedUnsupportedReason(catalogEntry))}</span>
      </div>`
    : `<section class="wizard-section wizard-connect-simple">
        ${isLocal
          ? `<p class="hint">${escapeHtml(t("wizard.localHint"))}</p>
             <button type="button" class="primary-button" data-wizard-connect data-provider-id="${pidHtml}" ${MIN}>${escapeHtml(t("wizard.connectNoKey"))}</button>`
          : isVertexOrAdc
            ? `<p class="hint">${escapeHtml(t("wizard.adcHint"))}</p>
               <button type="button" class="primary-button" data-wizard-connect data-provider-id="${pidHtml}" ${MIN}>${escapeHtml(t("wizard.connectAndTest"))}</button>`
            : `<label for="wizard-connect-key">${escapeHtml(t("wizard.apiKey"))}</label>
               <input id="wizard-connect-key" type="password" data-wizard-connect-key data-provider-id="${pidHtml}" placeholder="${escapeHtml(t("wizard.apiKeyPlaceholder"))}" autocomplete="off" ${MIN}>
               <button type="button" class="primary-button" data-wizard-connect data-provider-id="${pidHtml}" ${MIN}>${escapeHtml(t("wizard.connectAndTest"))}</button>`}
        ${connectResult}
      </section>`;

  return `<div class="provider-wizard" data-provider-id="${pidHtml}" data-wizard-step="2">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(t("wizard.step2Title", { provider: displayName }))}</h2>
        <p class="hint">${escapeHtml(t("wizard.step2Subtitle"))}</p>
      </div>
      <button type="button" class="icon-button" data-close-modal="1" data-wizard-close aria-label="${escapeHtml(t("common.close"))}" ${MIN}>×</button>
    </div>
    <div class="modal-body">
      <div class="wizard-step-nav">
        <button type="button" class="ghost-button small" data-wizard-back ${MIN}>${escapeHtml(t("wizard.back"))}</button>
        <span class="provider-auth-current">${wireBadge(wire)} ${authBadge(authMode)}</span>
      </div>
      ${connectSection}
      <details class="wizard-advanced" data-wizard-advanced ${expanded ? "open" : ""}>
        <summary data-wizard-advanced-toggle>${escapeHtml(t("wizard.advanced"))}</summary>
        <p class="hint">${escapeHtml(t("wizard.advancedHint"))}</p>
        <section class="wizard-section">
          <label for="wizard-provider-name">${escapeHtml(t("wizard.name"))}</label>
          <input id="wizard-provider-name" type="text" data-wizard-provider-name value="${pidHtml}" ${MIN}>
        </section>
        <section class="wizard-section">
          <label for="wizard-base-url">${escapeHtml(t("wizard.baseUrl"))}</label>
          <input id="wizard-base-url" type="text" data-wizard-base-url value="${escapeHtml(baseUrl)}" ${MIN}>
        </section>
        <section class="wizard-section">
          <label for="wizard-wire">${escapeHtml(t("wizard.wire"))}</label>
          <select id="wizard-wire" data-wizard-wire ${MIN}>${wireOptions(wire)}</select>
          <div class="hint">${escapeHtml(t("wizard.wireHint"))}</div>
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
          <p class="hint">${escapeHtml(t("wizard.multiKeyHint"))}</p>
          <div class="wizard-keys-scroll">
          <table class="wizard-key-table">
            <thead><tr><th scope="col">${escapeHtml(t("common.name"))}</th><th scope="col">${escapeHtml(t("wizard.keySecret"))}</th><th scope="col">${escapeHtml(t("wizard.keyPriority"))}</th><th scope="col">${escapeHtml(t("wizard.keyWeight"))}</th><th scope="col">${escapeHtml(t("wizard.keyEnabled"))}</th><th scope="col">${escapeHtml(t("wizard.keyTest"))}</th><th scope="col">${escapeHtml(t("common.remove"))}</th></tr></thead>
            <tbody>
              ${keys.map((key, index) => keyRow(key, index, pid)).join("")}
              ${addKeyRow(pid)}
            </tbody>
          </table>
          </div>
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
        <div class="modal-actions wizard-advanced-actions">
          <button type="button" class="ghost-button" data-wizard-discover ${MIN}>${escapeHtml(t("wizard.discover"))}</button>
          <button type="button" class="primary-button" data-wizard-save ${MIN}>${escapeHtml(t("wizard.save"))}</button>
        </div>
      </details>
    </div>
  </div>`;
}
