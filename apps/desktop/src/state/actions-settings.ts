// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Catalog, settings sync, locale, telemetry, diagnostics, bug reports and
//! update-management actions.

import { apiGet, apiPatch, apiPost, applyUpdateAndRestart, isTauri } from "../api/client";
import { isLocale, LOCALE_OPTIONS, t, type Locale } from "../i18n";
import type { Json } from "../lib/format";
import { THEME_OPTIONS } from "../lib/themes";
import { pickReadyChatModel, persistLocale, setBaseModel, state } from "./store";
import { el, hooks, syncWindowTitle } from "./actions-context";
import type { SessionRow, ThemeId, UpdateProgress, UpdateStatus } from "./types";

const THEME_IDS: readonly ThemeId[] = THEME_OPTIONS.map((option) => option.id);

export function isThemeId(value: unknown): value is ThemeId {
  return THEME_IDS.includes(value as ThemeId);
}

export async function refreshCatalog(): Promise<void> {
  try {
    const [providers, models, sessions] = await Promise.all([
      apiGet<Json>("/api/v1/providers"),
      apiGet<Json>("/api/v1/models"),
      apiGet<{ sessions: SessionRow[] }>("/api/v1/sessions"),
    ]);
    // The public list does not mark the source; builtin/custom are needed by
    // the UI so the delete button is shown only for removable providers.
    state.providers = [
      ...(providers.builtin ?? []).map((item: Json) => ({ source: "builtin", ...item })),
      ...(providers.custom ?? []).map((item: Json) => ({ source: "custom", ...item })),
    ];
    state.presets = providers.presets ?? [];
    state.models = models.models ?? [];
    state.sessions = sessions.sessions ?? [];
    const reconnected = !state.daemonOnline;
    state.daemonConnecting = false;
    state.daemonOnline = true;
    if (reconnected) hooks.onDaemonConnectionChanged?.(true);
    pickReadyChatModel();
    hooks.renderChat();
    if (state.sideTab === "sessions" || state.sideTab === "settings") hooks.renderSidePanel();
    el("#daemon-dot")?.classList.add("ready");
  } catch {
    const wasOnline = state.daemonOnline;
    state.daemonOnline = false;
    if (wasOnline) hooks.onDaemonConnectionChanged?.(false);
    el("#daemon-dot")?.classList.remove("ready");
    const envEl = el("#environment");
    if (envEl) {
      envEl.textContent = state.daemonConnecting
        ? t("status.connecting")
        : t("sidebar.daemonOffline");
    }
  }
}

export async function loadProvidersManage(): Promise<void> {
  try {
    const res = await apiGet<{ providers?: Json[] }>("/api/v1/providers/manage");
    if (Array.isArray(res.providers)) {
      state.providerManage = res.providers;
      state.providers = res.providers;
    }
  } catch {
    // Real daemon may be unavailable under mockDaemon; keep baseline list.
  }
  // Managed entries carry only ids and wires; Settings provider rows resolve
  // display names and auth hints from the catalog metadata by provider id.
  await loadProviderCatalog();
  if (state.settingsHubOpen) hooks.openSettingsHub();
}

export async function loadProviderLocalProbe(): Promise<void> {
  try {
    const res = await apiPost<{ servers?: Json[] }>("/api/v1/providers/local/probe", {});
    state.providerLocalServers = Array.isArray(res.servers) ? res.servers : [];
  } catch {
    // Offline or mock daemon: keep previously detected local servers.
  }
}

export async function loadProviderCatalog(query = ""): Promise<void> {
  try {
    const res = await apiGet<{ providers?: Json[] }>(
      `/api/v1/providers/catalog${query ? `?q=${encodeURIComponent(query)}` : ""}`,
    );
    state.providerCatalog = Array.isArray(res.providers) ? res.providers : [];
  } catch {
    // Graceful under mock/offline mode.
  }
}

export async function syncSettingsFromDaemon(): Promise<void> {
  try {
    const res = await apiGet<Json>(`/api/v1/settings?cwd=${encodeURIComponent(state.cwd)}`);
    if (isLocale(res.locale)) {
      persistLocale(res.locale);
      hooks.applyLocaleToChrome();
    }
    if (isThemeId(res.theme)) {
      state.theme = res.theme;
      localStorage.setItem("fcode-theme", state.theme);
      hooks.applyTheme();
    }
    if (typeof res.formal_mascot === "boolean") {
      state.formal = res.formal_mascot;
      localStorage.setItem("fcode-formal", state.formal ? "1" : "0");
    }
    if (typeof res.swarm_auto_routing === "boolean") {
      state.orchestratorMode = res.swarm_auto_routing ? "auto" : "manual";
      localStorage.setItem("fcode-orchestrator", state.orchestratorMode);
    }
    if (res.swarm_role_overrides && typeof res.swarm_role_overrides === "object") {
      state.swarmRoleOverrides = res.swarm_role_overrides as Record<string, string>;
    }
    if (typeof res.telemetry_otlp_endpoint === "string" || typeof res.otlp_endpoint === "string") {
      state.telemetryOtlpEndpoint = String(res.telemetry_otlp_endpoint ?? res.otlp_endpoint ?? "");
    }
    if (typeof res.telemetry_enabled === "boolean") {
      state.telemetryEnabled = res.telemetry_enabled;
    }
    if (typeof res.diagnostics_enabled === "boolean") {
      state.diagnosticsEnabled = res.diagnostics_enabled;
    }
    if (typeof res.crash_reports_enabled === "boolean") {
      state.crashReportsEnabled = res.crash_reports_enabled;
    }
    if (typeof res.update_check_enabled === "boolean") {
      state.updateCheckEnabled = res.update_check_enabled;
    }
    if (
      res.update_channel === "preview" ||
      res.update_channel === "rc" ||
      res.update_channel === "stable"
    ) {
      state.updateChannel = res.update_channel;
    }
    if (typeof res.update_auto_download_enabled === "boolean") {
      state.updateAutoDownload = res.update_auto_download_enabled;
    }
    if (typeof res.max_agent_steps === "number" && Number.isFinite(res.max_agent_steps)) {
      state.maxAgentSteps = Math.max(4, Math.min(512, Math.round(res.max_agent_steps)));
    }
    if (typeof res.onboarding_completed === "boolean") {
      state.onboardingCompleted = res.onboarding_completed;
      localStorage.setItem("fcode-onboarding-done", res.onboarding_completed ? "1" : "0");
    }
    // Remember the user's selected model across launches (workspace override
    // wins over the global default).
    const workspaceDefault =
      typeof res.workspace_override?.default_model === "string"
        ? res.workspace_override.default_model
        : "";
    const globalDefault = typeof res.default_model === "string" ? res.default_model : "";
    if (workspaceDefault.trim()) setBaseModel(workspaceDefault);
    else if (globalDefault.trim() && !state.model) setBaseModel(globalDefault);
  } catch {
    // Graceful under older mocks.
  }
}

export async function patchSettings(patch: Json): Promise<boolean> {
  if (isThemeId(patch.theme)) {
    state.theme = patch.theme;
    localStorage.setItem("fcode-theme", state.theme);
    hooks.applyTheme();
  }
  if (typeof patch.diagnostics_enabled === "boolean") {
    state.diagnosticsEnabled = patch.diagnostics_enabled;
  }
  if (typeof patch.crash_reports_enabled === "boolean") {
    state.crashReportsEnabled = patch.crash_reports_enabled;
  }
  if (typeof patch.update_check_enabled === "boolean") {
    state.updateCheckEnabled = patch.update_check_enabled;
  }
  if (
    patch.update_channel === "preview" ||
    patch.update_channel === "rc" ||
    patch.update_channel === "stable"
  ) {
    state.updateChannel = patch.update_channel;
  }
  if (typeof patch.update_auto_download_enabled === "boolean") {
    state.updateAutoDownload = patch.update_auto_download_enabled;
  }
  if (typeof patch.onboarding_completed === "boolean") {
    state.onboardingCompleted = patch.onboarding_completed;
    localStorage.setItem("fcode-onboarding-done", patch.onboarding_completed ? "1" : "0");
  }
  if (typeof patch.max_agent_steps === "number" && Number.isFinite(patch.max_agent_steps)) {
    state.maxAgentSteps = Math.max(4, Math.min(512, Math.round(patch.max_agent_steps)));
  }
  try {
    await apiPatch(`/api/v1/settings?cwd=${encodeURIComponent(state.cwd)}`, patch);
    return true;
  } catch {
    return false;
  }
}

/** Apply one of the nine shipped themes locally and persist it to the daemon. */
export async function setTheme(theme: string): Promise<boolean> {
  if (!isThemeId(theme)) return false;
  await patchSettings({ theme });
  return true;
}

export async function switchLocale(locale: Locale): Promise<void> {
  persistLocale(locale);
  hooks.applyLocaleToChrome();
  syncWindowTitle();
  hooks.renderChat();
  hooks.renderSidePanel();
  hooks.renderInspector();
  if (state.settingsHubOpen) hooks.openSettingsHub();
  if (state.automationsStudioOpen) hooks.openAutomationsStudio();
  await patchSettings({ locale });
  hooks.toast(t("toast.settingsSaved"));
}

export async function fetchSystemInfo(): Promise<void> {
  try {
    const res = await apiGet<Json>("/api/v1/system/info");
    state.systemInfo = res && typeof res === "object" ? res : null;
  } catch {
    // Browser mock or older daemon: fall back to local navigator metadata.
    state.systemInfo = null;
  }
  const os = String((state.systemInfo as any)?.os ?? navigator.platform ?? "unknown");
  const arch = String((state.systemInfo as any)?.arch ?? "unknown");
  state.systemInfo = {
    version: String((state.systemInfo as any)?.version ?? state.version),
    os,
    arch,
    target: String((state.systemInfo as any)?.target ?? "unknown"),
    commit: String((state.systemInfo as any)?.commit ?? "dev"),
    runtime: String((state.systemInfo as any)?.runtime ?? "web"),
    daemon: String((state.systemInfo as any)?.daemon ?? "fcode-daemon"),
    tauri: isTauri() ? "Tauri 2" : undefined,
  };
}

export function systemInfoMarkdown(): string {
  const info = state.systemInfo ?? {};
  return [
    "### fcode system info",
    "",
    `- fcode: v${String(info.version ?? state.version).replace(/^v/i, "")}`,
    `- Commit: \`${String(info.commit ?? "dev")}\``,
    `- Build target: \`${String(info.target ?? "unknown")}\``,
    `- OS / Arch: ${String(info.os ?? "unknown")} / ${String(info.arch ?? "unknown")}`,
    `- Runtime: ${String(info.runtime ?? "unknown")}${info.tauri ? ` / ${info.tauri}` : ""}`,
    `- Daemon: \`${String(info.daemon ?? "fcode-daemon")}\``,
  ].join("\n");
}

export async function copySystemInfo(): Promise<boolean> {
  if (!state.systemInfo) await fetchSystemInfo();
  try {
    await navigator.clipboard?.writeText(systemInfoMarkdown());
    return true;
  } catch {
    return false;
  }
}

export async function loadTelemetrySummary(): Promise<void> {
  try {
    state.telemetrySummary = await apiGet<Json>("/api/v1/telemetry/summary");
    if (state.sideTab === "settings") hooks.renderSidePanel();
    if (state.settingsHubOpen) hooks.openSettingsHub();
  } catch {
    // Keep previous summary under mock.
  }
}

export async function updateDiagnostics(enabled: boolean): Promise<void> {
  try {
    const res = await apiPost<Json>("/api/v1/telemetry/diagnostics", {
      diagnostics_enabled: enabled,
    });
    state.diagnosticsEnabled = Boolean(res.diagnostics_enabled ?? enabled);
    hooks.toast(`diagnostics · ${state.diagnosticsEnabled ? "on" : "off"}`);
    if (state.sideTab === "settings") hooks.renderSidePanel();
    if (state.settingsHubOpen) hooks.openSettingsHub();
  } catch (error) {
    hooks.toast(`diagnostics failed: ${String(error)}`);
  }
}

export async function buildBugReport(title?: string, notes?: string): Promise<void> {
  try {
    const res = await apiPost<{ title?: string; github_url?: string }>(
      "/api/v1/telemetry/bug-report",
      { title: title || null, notes: notes || null },
    );
    hooks.toast(res.github_url ? `bug report · ${res.github_url}` : "bug report drafted");
  } catch (error) {
    hooks.toast(`bug report failed: ${String(error)}`);
  }
}

function applyUpdateProgress(raw: unknown): void {
  if (!raw || typeof raw !== "object") return;
  const progress = raw as UpdateProgress;
  if (typeof progress.phase !== "string") return;
  state.updateProgress = progress;
  if (progress.phase === "ready_to_restart") {
    if (progress.path) state.updateStagedPath = String(progress.path);
    if (typeof progress.percent !== "number" || !Number.isFinite(progress.percent)) {
      progress.percent = 100;
    }
  } else if (progress.phase === "downloading" || progress.phase === "checking" || progress.phase === "error") {
    if (progress.phase === "error") state.updateReady = false;
  }
}

export async function fetchUpdateStatus(refresh = false): Promise<void> {
  try {
    const res = await apiGet<Json>(`/api/v1/update/status${refresh ? "?refresh=1" : ""}`);
    state.updateStatus = (res.update ?? res) as UpdateStatus;
    if (res.progress) applyUpdateProgress(res.progress);
    hooks.renderUpdatePill?.();
    if (state.sideTab === "settings") hooks.renderSidePanel();
    if (state.settingsHubOpen && state.settingsSection === "updates") hooks.openSettingsHub();
  } catch {
    // Keep the last known status under offline or older daemons.
  }
}

export async function applyUpdate(): Promise<void> {
  try {
    const res = await apiPost<Json>("/api/v1/update/apply", {});
    if (res.progress) applyUpdateProgress(res.progress);
    if (res.ok === false) {
      state.updateReady = false;
      state.updateStagedPath = "";
      hooks.toast(`update failed: ${String(res.error ?? "unknown")}`);
    } else {
      state.updateReady = true;
      state.updateStagedPath = String(res.path ?? "");
      hooks.toast(String(res.message ?? "update downloaded · sha256 verified"));
    }
    hooks.renderUpdatePill?.();
    await fetchUpdateStatus(true);
  } catch (error) {
    hooks.toast(`update failed: ${String(error)}`);
  }
}

/** Persist Sandbox/restore context and apply a verified update with restart. */
export async function restartToUpdate(): Promise<void> {
  const staged = state.updateStagedPath || String(state.updateProgress?.path ?? "");
  if (!staged) {
    hooks.toast(t("updater.downloadError", { error: "no staged update is ready" }));
    return;
  }
  const restore = {
    workspaces: state.workspaces,
    active_session_id: state.session,
    locale: state.locale,
    theme: state.theme,
  } as unknown as Json;
  try {
    const result = await applyUpdateAndRestart(staged, restore);
    if (result.ok) hooks.onDaemonConnectionChanged?.(true);
    if (result.ok && result.restarted) {
      hooks.toast(t("updater.restarting"));
      return;
    }
    if (result.ok) {
      hooks.toast(t("updater.restartManual"));
      return;
    }
    hooks.toast(t("updater.restartFailed", { error: result.message ?? "unknown" }));
  } catch (error) {
    hooks.toast(t("updater.restartFailed", { error: String(error) }));
  }
}

/** Slash commands owned by the settings surface. */
export async function handleSettingsSlash(command: string, arg: string): Promise<boolean> {
  if (command === "/language") {
    const codes = LOCALE_OPTIONS.map((option) => option.code);
    const next = isLocale(arg)
      ? arg
      : codes[(codes.indexOf(state.locale) + 1) % codes.length];
    await switchLocale(next);
    return true;
  }
  if (command === "/usage" || command === "/telemetry") {
    state.sideTab = "settings";
    state.settingsSection = "telemetry";
    await loadTelemetrySummary();
    hooks.openSettingsHub();
    return true;
  }
  if (command === "/theme") {
    if (!arg) {
      hooks.toast(`theme · ${state.theme}`);
      return true;
    }
    if (await setTheme(arg)) hooks.toast(`theme · ${arg}`);
    else hooks.toast(`unknown theme · ${THEME_IDS.join(", ")}`);
    return true;
  }
  if (command === "/update") {
    await fetchUpdateStatus(true);
    hooks.toast(state.updateStatus ? `update · ${state.updateStatus.status}` : "update status unavailable");
    return true;
  }
  if (command === "/bug-report") {
    await buildBugReport(arg || undefined);
    return true;
  }
  return false;
}
