// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Central reactive store and state helpers for the desktop shell.

import desktopPkg from "../../package.json";
import { isLocale, setLocale, type Locale } from "../i18n";
import { workspaceName } from "../lib/format";
import { THEME_OPTIONS } from "../lib/themes";
import {
  isOrchestratorMode,
  isPermissionMode,
  isReasoningEffort,
  type MessageView,
  type QueuedPrompt,
  type ThemeId,
  type UiState,
  type WorkspaceEntry,
} from "./types";

const WORKSPACE_STORAGE = "fcode-workspaces";
const LOCALE_STORAGE = "fcode-locale";
const DEFAULT_MODEL = "";

const THEME_IDS: readonly ThemeId[] = THEME_OPTIONS.map((option) => option.id);

function isStoredThemeId(value: unknown): value is ThemeId {
  return typeof value === "string" && THEME_IDS.includes(value as ThemeId);
}

/**
 * Read a stored union value safely: a stale or hand-edited localStorage key
 * must never inject an invalid union member into the live state (F-11).
 */
function storedUnion<T extends string>(
  raw: string | null,
  validate: (value: unknown) => value is T,
  fallback: T,
): T {
  return validate(raw) ? raw : fallback;
}

/**
 * Temporary test/e2e workspaces and platform temp directories must never leak
 * into the persistent sidebar workspace list.
 */
export function isEphemeralWorkspacePath(path: string): boolean {
  const normalized = String(path ?? "").replace(/\\/g, "/").toLowerCase();
  return (
    normalized.includes("appdata/local/temp/") ||
    normalized.includes("/temp/fcode-") ||
    normalized.includes("/tmp/fcode-") ||
    normalized.includes("fcode-e2e-") ||
    normalized.includes("fcode-win-")
  );
}

export function loadWorkspaces(): WorkspaceEntry[] {
  try {
    const parsed = JSON.parse(localStorage.getItem(WORKSPACE_STORAGE) ?? "[]") as WorkspaceEntry[];
    if (!Array.isArray(parsed)) return [];
    const valid = parsed.filter((entry) => typeof entry.path === "string");
    const pruned = valid.filter((entry) => !isEphemeralWorkspacePath(entry.path));
    if (pruned.length !== parsed.length) {
      localStorage.setItem(WORKSPACE_STORAGE, JSON.stringify(pruned.slice(0, 12)));
    }
    return pruned.slice(0, 12);
  } catch {
    return [];
  }
}

export function saveWorkspaces(): void {
  localStorage.setItem(WORKSPACE_STORAGE, JSON.stringify(state.workspaces.slice(0, 12)));
}

export function loadStoredLocale(): Locale {
  const saved = localStorage.getItem(LOCALE_STORAGE);
  const initial: Locale = isLocale(saved) ? saved : "en";
  setLocale(initial);
  return initial;
}

export function persistLocale(locale: Locale): void {
  state.locale = locale;
  localStorage.setItem(LOCALE_STORAGE, locale);
  setLocale(locale);
  if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
    void import("../bindings")
      .then(({ commands }) => commands.traySetLocale(locale))
      .catch(() => {});
  }
}

export const collapsedProjects = new Set<string>();

/** Projects removed from the sidebar workspace list (never deleted on disk). */
export const dismissedProjects = new Set<string>();

export function dismissWorkspace(path: string): void {
  dismissedProjects.add(path);
  state.workspaces = state.workspaces.filter((entry) => entry.path !== path);
  saveWorkspaces();
}

export function restoreDismissedProject(path: string): void {
  dismissedProjects.delete(path);
}

export function rememberWorkspace(path: string, pinned = false): void {
  if (!path || isEphemeralWorkspacePath(path)) return;
  dismissedProjects.delete(path);
  const name = workspaceName(path);
  const existing = state.workspaces.find((entry) => entry.path === path);
  state.workspaces = [
    { path, name, pinned: pinned || existing?.pinned || false, lastUsed: Date.now() },
    ...state.workspaces.filter((entry) => entry.path !== path),
  ].slice(0, 12);
  saveWorkspaces();
}

export const state: UiState = {
  cwd: "",
  branch: "",
  daemon: "",
  version: desktopPkg.version,
  daemonOnline: false,
  daemonConnecting: false,
  locale: loadStoredLocale(),
  session: null,
  sessionSummary: null,
  workspaceBaseline: null,
  sessionSpend: null,
  sessionStatus: "idle",
  verificationStatus: "not_checked",
  verificationChecks: [],
  title: "new session",
  model: DEFAULT_MODEL,
  models: [],
  modelProfiles: [],
  providers: [],
  providerManage: [],
  providerCatalog: [],
  presets: [],
  sessions: [],
  messages: [],
  events: [],
  lastSeq: 0,
  selectionEpoch: 0,
  pending: false,
  creating: false,
  diff: [],
  diffMode: "unified",
  diffCall: null,
  diffPath: null,
  diffFilter: "",
  extensions: null,
  pluginsRuntime: null,
  pluginsTab: "plugins",
  settingsSection: "providers",
  settingsHubOpen: false,
  automationsStudioOpen: false,
  automationSuggestions: [],
  automationDraft: null,
  telemetrySummary: null,
  telemetryOtlpEndpoint: "",
  telemetryEnabled: false,
  diagnosticsEnabled: false,
  maxAgentSteps: 64,
  crashReportsEnabled: false,
  systemInfo: null,
  updateCheckEnabled: true,
  updateChannel: "stable",
  updateAutoDownload: true,
  onboardingCompleted: localStorage.getItem("fcode-onboarding-done") === "1",
  updateStatus: null,
  updateProgress: null,
  updateReady: false,
  updateStagedPath: "",
  discoveredRepos: [],
  selectedRepoPath: null,
  discoveredEnvironments: [],
  activeEnvironmentId: (() => {
    try {
      return localStorage.getItem("fcode-environment") || "local";
    } catch {
      return "local";
    }
  })(),
  artifacts: [],
  activeArtifactId: null,
  artifactsOpen: false,
  swarm: null,
  swarmRuns: [],
  orchestratorMode: storedUnion(localStorage.getItem("fcode-orchestrator"), isOrchestratorMode, "auto"),
  swarmRoleOverrides: {},
  schedules: [],
  sessionMcp: null,
  sessionRuntimeMode: "",
  sessionSystemPromptAppend: "",
  sessionMaxSteps: null,
  sessionMaxTokens: null,
  sessionTrustMcp: false,
  sessionMcpServers: [],
  turnMaxSteps: null,
  turnMaxTokens: null,
  turnModel: "",
  mcp: [],
  mcpRuntime: null,
  memory: [],
  memoryFilter: "",
  workspaceFiles: [],
  sideTab: "sessions",
  inspector: "swarm",
  polling: false,
  loadingMemory: false,
  terminalTab: "pty",
  theme: storedUnion(localStorage.getItem("fcode-theme"), isStoredThemeId, "dark"),
  permissionMode: storedUnion(localStorage.getItem("fcode-permission"), isPermissionMode, "auto-edit"),
  reasoning: storedUnion(localStorage.getItem("fcode-reasoning"), isReasoningEffort, "high"),
  workspaces: loadWorkspaces(),
  attachments: [],
  queuedPrompt: null,
  queuedPrompts: [],
  commandSelection: 0,
  approval: null,
  approvalInspect: false,
  formal: localStorage.getItem("fcode-formal") === "1",
  activeView: "chat",
  activity: "idle",
  modelCatalogFilter: "",
  modelCatalogReadyOnly: false,
  providerCatalogFilter: "",
  providerLocalServers: [],
  providerWizardStep: 1,
  providerWizardSelected: "",
  providerConnectTest: null,
  providerWizardAdvanced: false,
  verticalPacks: [],
  activeVertical: null,
  activeVerticalMode: null,
  verticalPanelData: {},
  verticalStatusPills: [],
  verticalStatusPillsError: "",
  verticalSettings: [],
  verticalSettingsError: "",
  sessionNotes: [],
  sessionNotesError: "",
  viewSequence: 0,
};

/** Normalize model route strings by stripping any appended `#effort` suffix. */
export function stripEffort(route: string | null | undefined): string {
  return String(route ?? "").split("#")[0].trim();
}

/** Update the active base model cleanly without leaking `#effort`. */
export function setBaseModel(route: string | null | undefined): void {
  const clean = stripEffort(route);
  if (clean) state.model = clean;
}

/**
 * Keep the selected model if it is ready (or if no ready model exists yet);
 * otherwise switch automatically to the first ready chat model.
 */
export function pickReadyChatModel(): void {
  const chatModels = state.models.filter((item) => item.capability === "chat" && Boolean(item.route));
  if (chatModels.length === 0) {
    if (!state.model) state.model = "";
    return;
  }
  if (!state.model) {
    const firstReady = chatModels.find((item) => Boolean(item.ready));
    state.model = firstReady?.route ? stripEffort(String(firstReady.route)) : "";
    return;
  }
  const current = chatModels.find((item) => stripEffort(item.route) === state.model);
  if (current?.ready) return;
  const firstReady = chatModels.find((item) => Boolean(item.ready));
  if (firstReady?.route) {
    setBaseModel(String(firstReady.route));
  } else {
    state.model = "";
  }
}

export function hasReadyChatModel(): boolean {
  return state.models.some((item) => item.capability === "chat" && Boolean(item.ready));
}

export function togglePinnedWorkspace(path: string): void {
  const entry = state.workspaces.find((item) => item.path === path);
  if (!entry) return;
  entry.pinned = !entry.pinned;
  saveWorkspaces();
}

export function enqueuePrompt(
  text: string,
  kind: QueuedPrompt["kind"] = "follow-up",
  sessionId?: string,
): void {
  const clean = text.trim();
  if (!clean) return;
  const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
  const origin = `${sessionId ?? ""}`.trim();
  const entry: QueuedPrompt = origin
    ? { id, text: clean, kind, sessionId: origin }
    : { id, text: clean, kind };
  if (kind === "steer") {
    state.queuedPrompts.unshift(entry);
  } else {
    state.queuedPrompts.push(entry);
  }
  state.queuedPrompt = state.queuedPrompts[0]?.text ?? null;
}

export function dequeuePrompt(): QueuedPrompt | null {
  const next = state.queuedPrompts.shift() ?? null;
  state.queuedPrompt = state.queuedPrompts[0]?.text ?? null;
  return next;
}

export function removeQueuedPrompt(id: string): void {
  state.queuedPrompts = state.queuedPrompts.filter((item) => item.id !== id);
  state.queuedPrompt = state.queuedPrompts[0]?.text ?? null;
}

export function resolvedThemeId(): Exclude<ThemeId, "system"> {
  if (state.theme === "system") {
    return window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
  }
  return state.theme;
}

export function resolvedTheme(): "dark" | "light" {
  const id = resolvedThemeId();
  return id === "light" || id === "solarized-light" ? "light" : "dark";
}

export function activityForState(): UiState["activity"] {
  if (state.swarm?.status === "running") return "swarm";
  if (state.approval?.state === "pending") return "thinking";
  if (state.pending) return state.messages.some((m) => m.tools.some((t) => t.ok === undefined)) ? "working" : "thinking";
  const last = state.messages.at(-1);
  if (last?.role === "error") return "error";
  if (last?.role === "assistant" && state.messages.length > 0) return "success";
  return "idle";
}

/** Coalesce token deltas into at most one DOM update per 50 ms. */
export const STREAM_RENDER_DELAY_MS = 50;

interface StreamingDeltaBuffer {
  sessionId: string;
  turnId: string;
  text: string;
  reasoning: string;
}

let streamingDeltaBuffer: StreamingDeltaBuffer | null = null;
/** Turn the provisional assistant bubble is streaming, or null when unknown. */
let provisionalTurnId: string | null = null;
/** Recent turns whose durable terminal event was applied, oldest first. */
const finalizedTurnIds: string[] = [];
const finalizedTurns = new Set<string>();
const FINALIZED_TURN_MEMORY = 64;
let streamingRenderTimer: ReturnType<typeof setTimeout> | null = null;
let streamingRenderFrame: number | null = null;
let streamingRenderCallback: (() => void) | null = null;

/**
 * Remembers that `turnId` finished durably. Deltas that only that turn can name
 * are stale afterwards: their text is already inside the durable message, so
 * accepting them would append text the transcript already shows.
 */
export function finalizeStreamTurn(turnId: string): void {
  if (!turnId || finalizedTurns.has(turnId)) return;
  if (finalizedTurnIds.length >= FINALIZED_TURN_MEMORY) {
    const evicted = finalizedTurnIds.shift();
    if (evicted) finalizedTurns.delete(evicted);
  }
  finalizedTurnIds.push(turnId);
  finalizedTurns.add(turnId);
  if (provisionalTurnId === turnId) provisionalTurnId = null;
}

/** Whether `turnId` already reached a durable terminal event. */
export function isFinalizedTurn(turnId: string): boolean {
  return Boolean(turnId) && finalizedTurns.has(turnId);
}

/** Turn the provisional assistant bubble belongs to, when known. */
export function provisionalStreamingTurn(): string | null {
  return provisionalTurnId;
}

/** Register the DOM render callback used after coalesced delta flushes. */
export function setStreamingRenderCallback(callback: (() => void) | null): void {
  streamingRenderCallback = callback;
}

/** Cancel any pending coalesced delta flush. */
export function cancelStreamingRender(): void {
  if (streamingRenderTimer !== null) {
    clearTimeout(streamingRenderTimer);
    streamingRenderTimer = null;
  }
  if (streamingRenderFrame !== null && typeof cancelAnimationFrame === "function") {
    cancelAnimationFrame(streamingRenderFrame);
  }
  streamingRenderFrame = null;
}

/** Turn the buffered, not-yet-flushed deltas belong to, when known. */
export function streamingBufferTurn(): string | null {
  return streamingDeltaBuffer?.turnId || null;
}

/** Drop buffered deltas and cancel the pending flush (session switch/reset). */
export function clearStreamingDeltas(): void {
  cancelStreamingRender();
  streamingDeltaBuffer = null;
  provisionalTurnId = null;
}

/** Apply buffered deltas to the provisional assistant message and render once. */
export function flushStreamingDeltas(): void {
  cancelStreamingRender();
  const buffer = streamingDeltaBuffer;
  streamingDeltaBuffer = null;
  if (!buffer || state.session !== buffer.sessionId) return;
  if (!buffer.text && !buffer.reasoning) return;
  const turnId = buffer.turnId || null;
  const last = state.messages.at(-1);
  let target: MessageView;
  // Only the bubble that is streaming this very turn may be extended, so two
  // turns can never share one provisional message.
  if (last?.role === "assistant" && last.streaming && provisionalTurnId === turnId) {
    target = last;
  } else {
    if (last?.role === "assistant" && last.streaming && provisionalTurnId !== turnId) {
      // A newer turn is streaming: the previous provisional bubble will never
      // be extended, so it leaves the live state instead of two bubbles
      // looking live at once.
      delete last.streaming;
    }
    target = { role: "assistant", text: "", tools: [], streaming: true };
    state.messages.push(target);
    provisionalTurnId = turnId;
  }
  target.text += buffer.text;
  if (buffer.reasoning) {
    target.reasoning = (target.reasoning ?? "") + buffer.reasoning;
  }
  streamingRenderCallback?.();
}

function scheduleStreamingFlush(): void {
  if (streamingRenderTimer !== null || streamingRenderFrame !== null) return;
  if (typeof requestAnimationFrame === "function") {
    streamingRenderFrame = requestAnimationFrame(() => {
      streamingRenderFrame = null;
      flushStreamingDeltas();
    });
    return;
  }
  streamingRenderTimer = setTimeout(() => {
    streamingRenderTimer = null;
    flushStreamingDeltas();
  }, STREAM_RENDER_DELAY_MS);
}

/** Buffer one live assistant delta for the active session. */
export function queueAssistantDelta(
  sessionId: string,
  text: string,
  reasoning = "",
  turnId = "",
): void {
  if (!sessionId || state.session !== sessionId) return;
  if (!text && !reasoning) return;
  if (isFinalizedTurn(turnId)) return;
  if (streamingDeltaBuffer?.sessionId === sessionId && streamingDeltaBuffer.turnId === turnId) {
    // Same run: keep coalescing.
  } else {
    // A different turn starts: settle the previous run first so its text is
    // never merged into the new turn's bubble.
    if (streamingDeltaBuffer) flushStreamingDeltas();
    streamingDeltaBuffer = { sessionId, turnId, text: "", reasoning: "" };
  }
  streamingDeltaBuffer.text += text;
  streamingDeltaBuffer.reasoning += reasoning;
  scheduleStreamingFlush();
}
