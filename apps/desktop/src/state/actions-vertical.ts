// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Vertical workbench, declarative panel, and session notes actions.

import { apiDelete, apiGet, apiPost, apiPut } from "../api/client";
import { t } from "../i18n";
import type { Json } from "../lib/format";
import {
  parsePackSettingsPayload,
  parseStatusPillsPayload,
} from "../lib/vertical-contracts";
import { PERMISSION_MODES, type PermissionMode } from "./types";
import { resolvedTheme, state } from "./store";
import { hooks } from "./actions-context";

function safeHex(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return /^#[0-9a-fA-F]{6}$/.test(trimmed) ? trimmed : null;
}

function parseRgb(hex: string): [number, number, number] | null {
  const value = safeHex(hex);
  if (!value) return null;
  return [
    parseInt(value.slice(1, 3), 16),
    parseInt(value.slice(3, 5), 16),
    parseInt(value.slice(5, 7), 16),
  ];
}

function luminance(rgb: [number, number, number]): number {
  const channel = (part: number) => {
    const normalized = part / 255;
    return normalized <= 0.03928 ? normalized / 12.92 : ((normalized + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2]);
}

function contrastRatio(left: [number, number, number], right: [number, number, number]): number {
  const l1 = luminance(left);
  const l2 = luminance(right);
  const bright = Math.max(l1, l2);
  const dark = Math.min(l1, l2);
  return (bright + 0.05) / (dark + 0.05);
}

function refreshViews(): void {
  try {
    hooks?.renderChat?.();
    hooks?.renderInspector?.();
  } catch {
    // Boot hooks may not be registered during early initialization.
  }
}

/** Apply the active vertical surgical accent without touching theme contrast. */
export function applyVerticalAccent(): void {
  const root = document.documentElement;
  const pack = state.activeVertical as any;
  const accent = safeHex(pack?.accent_hex);
  if (!accent) {
    root.style.removeProperty("--vertical-accent");
    root.style.removeProperty("--vertical-accent-ink");
    root.style.removeProperty("--vertical-accent-soft");
    return;
  }
  const light = resolvedTheme() === "light";
  const surfaceText = light ? "#111318" : "#eceef2";
  const surfaceRgb: [number, number, number] = light ? [255, 255, 255] : [27, 29, 34];
  const fallbackInk = light ? "#111318" : "#eceef2";
  const declaredInk = safeHex(light ? pack?.accent_ink_light : pack?.accent_ink_dark);
  let ink = declaredInk ?? fallbackInk;
  const inkRgb = parseRgb(ink);
  if (!inkRgb || contrastRatio(inkRgb, surfaceRgb) < 4.5) {
    ink = surfaceText;
  }
  root.style.setProperty("--vertical-accent", accent);
  root.style.setProperty("--vertical-accent-ink", ink);
  root.style.setProperty("--vertical-accent-soft", `${accent}1f`);
}

function clearVerticalExtensionState(): void {
  state.verticalStatusPills = [];
  state.verticalStatusPillsError = "";
  state.verticalSettings = [];
  state.verticalSettingsError = "";
}

function activeVerticalTarget(): string {
  const pack = state.activeVertical as any;
  return String(pack?.id ?? pack?.plugin ?? "").trim();
}

/** Discover active vertical workbench packs from the daemon. */
export async function loadVerticals(): Promise<void> {
  try {
    const res = await apiGet<Json>("/api/v1/verticals");
    state.verticalPacks = Array.isArray(res.vertical_packs) ? res.vertical_packs : [];
    const activeId = (state.activeVertical as any)?.id;
    if (activeId && !state.verticalPacks.some((pack: any) => pack?.id === activeId)) {
      state.activeVertical = null;
      state.activeVerticalMode = null;
      state.verticalPanelData = {};
      clearVerticalExtensionState();
      applyVerticalAccent();
    }
    refreshViews();
  } catch {
    // Keep the last known packs on transient failures or older daemons.
  }
}

function applySessionVerticalResponse(value: Json): void {
  const pack = (value as any).vertical ?? null;
  const mode = (value as any).mode ?? null;
  state.activeVertical = pack;
  state.activeVerticalMode = mode;
  clearVerticalExtensionState();
  const permission = String((value as any).permission_mode ?? "");
  if (PERMISSION_MODES.includes(permission as PermissionMode)) {
    state.permissionMode = permission as PermissionMode;
    localStorage.setItem("fcode-permission", state.permissionMode);
  }
  applyVerticalAccent();
}

/** Load the active vertical/mode for one session. */
export async function loadSessionVertical(sessionId?: string): Promise<void> {
  const target = (sessionId ?? state.session ?? "").trim();
  if (!target) {
    state.activeVertical = null;
    state.activeVerticalMode = null;
    state.verticalPanelData = {};
    clearVerticalExtensionState();
    applyVerticalAccent();
    refreshViews();
    return;
  }
  try {
    const value = await apiGet<Json>(
      `/api/v1/sessions/${encodeURIComponent(target)}/vertical`,
    );
    if ((state.session ?? "") !== target) return;
    applySessionVerticalResponse(value);
    refreshViews();
    await Promise.all([
      loadVerticalPanels(),
      loadVerticalStatusPills(),
      loadVerticalSettings(),
    ]);
  } catch {
    // Older daemon or transient failure: keep the current presentation.
  }
}

/** Fetch evaluated status pills for the active vertical, failing closed on bad payloads. */
export async function loadVerticalStatusPills(): Promise<void> {
  const target = activeVerticalTarget();
  if (!target) {
    state.verticalStatusPills = [];
    state.verticalStatusPillsError = "";
    refreshViews();
    return;
  }
  try {
    const query = new URLSearchParams();
    if (state.cwd) query.set("cwd", state.cwd);
    const suffix = query.toString();
    const value = await apiGet<Json>(
      `/api/v1/verticals/${encodeURIComponent(target)}/status-pills${suffix ? `?${suffix}` : ""}`,
    );
    if (activeVerticalTarget() !== target) return;
    const pills = parseStatusPillsPayload(value);
    state.verticalStatusPills = pills;
    state.verticalStatusPillsError = "";
  } catch (error) {
    if (activeVerticalTarget() !== target) return;
    state.verticalStatusPills = [];
    state.verticalStatusPillsError = String((error as Error)?.message ?? error).slice(0, 160);
  }
  refreshViews();
}

/** Fetch pack-scoped settings for the active vertical, failing closed on bad payloads. */
export async function loadVerticalSettings(): Promise<void> {
  const target = activeVerticalTarget();
  if (!target) {
    state.verticalSettings = [];
    state.verticalSettingsError = "";
    refreshViews();
    return;
  }
  try {
    const value = await apiGet<Json>(
      `/api/v1/verticals/${encodeURIComponent(target)}/settings`,
    );
    if (activeVerticalTarget() !== target) return;
    state.verticalSettings = parsePackSettingsPayload(value);
    state.verticalSettingsError = "";
  } catch (error) {
    if (activeVerticalTarget() !== target) return;
    state.verticalSettings = [];
    state.verticalSettingsError = String((error as Error)?.message ?? error).slice(0, 160);
  }
  refreshViews();
}

/** Persist validated pack settings through the daemon PUT endpoint. */
export async function saveVerticalSettings(values: Record<string, unknown>): Promise<boolean> {
  const target = activeVerticalTarget();
  if (!target) return false;
  try {
    const value = await apiPut<Json>(
      `/api/v1/verticals/${encodeURIComponent(target)}/settings`,
      { values },
    );
    if (activeVerticalTarget() !== target) return false;
    state.verticalSettings = parsePackSettingsPayload(value);
    state.verticalSettingsError = "";
    hooks?.toast?.(t("vertical.settingsSaved"));
    refreshViews();
    return true;
  } catch (error) {
    hooks?.toast?.(t("vertical.settingsFailed", { error: String(error) }));
    return false;
  }
}

/** Fetch declarative panels for the active vertical, optionally filtered by refresh trigger. */
export async function loadVerticalPanels(refreshOn?: string): Promise<void> {
  const pack = state.activeVertical as any;
  if (!pack?.id) {
    state.verticalPanelData = {};
    if (refreshOn === "turn_end") void loadVerticalStatusPills();
    return;
  }
  if (refreshOn === "turn_end") void loadVerticalStatusPills();
  const panels = (Array.isArray(pack.panels) ? pack.panels : []).filter((panel: any) => {
    if (!refreshOn) return true;
    const trigger = String(panel?.refresh_on ?? "manual");
    if (refreshOn === "turn_end") return trigger === "turn_end";
    if (refreshOn === "session_start") return trigger === "session_start";
    return true;
  });
  const next: Record<string, { data?: Json; error?: string; loading?: boolean }> = {
    ...state.verticalPanelData,
  };
  const targets: Array<{ panelId: string; query: string }> = [];
  for (const panel of panels) {
    const panelId = String(panel?.id ?? "");
    if (!panelId) continue;
    if (!next[panelId]?.data) next[panelId] = { loading: true };
    const query = new URLSearchParams();
    if (state.cwd) query.set("cwd", state.cwd);
    if (state.session) query.set("session_id", state.session);
    targets.push({ panelId, query: query.toString() });
  }
  state.verticalPanelData = next;
  if (!refreshOn) refreshViews();
  await Promise.allSettled(
    targets.map(async ({ panelId, query }) => {
      try {
        const value = await apiGet<Json>(
          `/api/v1/verticals/${encodeURIComponent(String(pack.id))}/panels/${encodeURIComponent(panelId)}?${query}`,
        );
        next[panelId] = { data: (value as any).data as Json };
      } catch (error) {
        next[panelId] = { error: String((error as Error)?.message ?? error) };
      }
    }),
  );
  state.verticalPanelData = next;
  refreshViews();
}

/** Activate, switch, or clear a vertical/mode for the active session. */
export async function activateVertical(body: Record<string, unknown>): Promise<boolean> {
  const target = (state.session ?? "").trim();
  if (!target) {
    hooks?.toast?.(t("vertical.noSession"));
    return false;
  }
  try {
    const value = await apiPost<Json>(
      `/api/v1/sessions/${encodeURIComponent(target)}/vertical`,
      body,
    );
    applySessionVerticalResponse(value);
    refreshViews();
    await Promise.all([
      loadVerticalPanels(),
      loadVerticalStatusPills(),
      loadVerticalSettings(),
    ]);
    let label = String(
      (value as any)?.mode?.label ??
        (value as any)?.vertical?.display_name ??
        t("vertical.cleared"),
    );
    const mcpError = (value as any)?.mcp_error;
    if (typeof mcpError === "string" && mcpError.trim()) {
      label = `${label} · MCP warning: ${mcpError.trim().slice(0, 120)}`;
    }
    hooks?.toast?.(t("vertical.active", { label }));
    return true;
  } catch (error) {
    hooks?.toast?.(t("vertical.failed", { error: String(error) }));
    return false;
  }
}

function verticalModeSlashCommand(command: string): string | null {
  const trimmed = command.trim();
  if (!trimmed) return null;
  const slash = trimmed.startsWith("/") ? trimmed : `/${trimmed}`;
  const packs = Array.isArray(state.verticalPacks) ? (state.verticalPacks as any[]) : [];
  const active = state.activeVertical as any;
  const candidates = active ? [active, ...packs] : packs;
  for (const pack of candidates) {
    const modes = Array.isArray(pack?.modes) ? pack.modes : [];
    if (modes.some((mode: any) => String(mode?.slash_command ?? "").toLowerCase() === slash.toLowerCase())) {
      return slash;
    }
  }
  return null;
}

/** Run a declarative panel action command or vertical mode command. */
export async function runVerticalPanelAction(command: string, args: string[] = []): Promise<void> {
  const trimmed = command.trim();
  if (!trimmed) return;
  const slash = verticalModeSlashCommand(trimmed);
  if (slash) {
    await activateVertical({ slash_command: slash });
    return;
  }
  try {
    const res = await apiPost<Json>("/api/v1/commands/run", {
      command: trimmed,
      args: args.map((value) => String(value)),
      cwd: state.cwd,
    });
    const output = String((res as any).output ?? "").trim();
    hooks?.toast?.(
      t("vertical.panelActionOk", {
        command: String((res as any).command ?? trimmed),
      }),
    );
    if (output) {
      state.messages.push({
        role: "system",
        text: `${String((res as any).command ?? trimmed)} · ${String((res as any).plugin ?? "plugin")}\n${output}`,
        tools: [],
      });
      hooks?.renderChat?.();
    }
    await loadVerticalPanels();
  } catch (error) {
    hooks?.toast?.(t("vertical.panelActionFailed", { error: String(error) }));
  }
}

/** Execute one guided declarative action with validated fields. */
export async function runVerticalGuidedAction(params: {
  panelId: string;
  actionId: string;
  command: string;
  fields: Record<string, unknown>;
}): Promise<boolean> {
  const pack = state.activeVertical as any;
  const plugin = String(pack?.plugin ?? pack?.id ?? "").trim();
  const vertical = String(pack?.id ?? plugin).trim();
  if (!plugin || !params.actionId) return false;
  const modeSlash = verticalModeSlashCommand(params.command);
  if (modeSlash) {
    return activateVertical({ slash_command: modeSlash });
  }
  try {
    const res = await apiPost<Json>(
      `/api/v1/plugins/${encodeURIComponent(plugin)}/execute`,
      {
        command: params.command,
        action: params.actionId,
        fields: params.fields,
        cwd: state.cwd,
        vertical,
        panel: params.panelId,
      },
    );
    const output = String((res as any).output ?? "").trim();
    hooks?.toast?.(t("vertical.panelActionOk", { command: params.command }));
    if (output) {
      state.messages.push({
        role: "system",
        text: `${params.command} · ${plugin}\n${output}`,
        tools: [],
      });
      hooks?.renderChat?.();
    }
    await Promise.allSettled([
      loadVerticalPanels(),
      loadVerticalStatusPills(),
      loadVerticalSettings(),
    ]);
    return true;
  } catch (error) {
    hooks?.toast?.(t("vertical.panelActionFailed", { error: String(error) }));
    return false;
  }
}

/** Fetch per-session notes. */
export async function loadSessionNotes(sessionId?: string): Promise<void> {
  const target = (sessionId ?? state.session ?? "").trim();
  if (!target) {
    state.sessionNotes = [];
    state.sessionNotesError = "";
    refreshViews();
    return;
  }
  try {
    const value = await apiGet<Json>(
      `/api/v1/sessions/${encodeURIComponent(target)}/notes`,
    );
    if ((state.session ?? "") !== target) return;
    state.sessionNotes = Array.isArray((value as any).notes) ? (value as any).notes : [];
    state.sessionNotesError = "";
    refreshViews();
  } catch (error) {
    if ((state.session ?? "") === target) {
      state.sessionNotesError = String((error as Error)?.message ?? error);
      refreshViews();
    }
  }
}

/** Add a note to the active session. */
export async function addSessionNote(title: string, body: string): Promise<boolean> {
  const target = (state.session ?? "").trim();
  if (!target) {
    hooks?.toast?.(t("notes.noActive"));
    return false;
  }
  if (!title.trim() && !body.trim()) return false;
  try {
    await apiPost<Json>(`/api/v1/sessions/${encodeURIComponent(target)}/notes`, {
      title,
      body,
    });
    await loadSessionNotes(target);
    hooks?.toast?.(t("notes.saved"));
    return true;
  } catch (error) {
    hooks?.toast?.(t("notes.failed", { error: String(error) }));
    return false;
  }
}

/** Delete one note from the active session. */
export async function deleteSessionNote(noteId: string): Promise<void> {
  const target = (state.session ?? "").trim();
  if (!target || !noteId) return;
  try {
    await apiDelete(
      `/api/v1/sessions/${encodeURIComponent(target)}/notes/${encodeURIComponent(noteId)}`,
    );
    await loadSessionNotes(target);
    hooks?.toast?.(t("notes.deleted"));
  } catch (error) {
    hooks?.toast?.(t("notes.deleteFailed", { error: String(error) }));
  }
}
