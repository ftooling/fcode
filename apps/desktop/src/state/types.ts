// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared desktop state types.

import type { Locale } from "../i18n";
import type { Json } from "../lib/format";

export type ShellView = "chat" | "automations" | "mcp" | "plugins" | "models" | "memory" | "settings";

export type Result<T> = { status: "ok"; data: T } | { status: "error"; error: unknown };

export interface ToolView {
  callId: string;
  tool: string;
  target: string;
  ok?: boolean;
  output: string;
}
export interface VerificationCheckView {
  name: string;
  program: string;
  args: string[];
  passed: boolean;
  exitCode?: number | null;
  durationMs: number;
  timedOut: boolean;
  output: string;
}
export interface MessageImageView {
  name?: string;
  mimeType?: string;
  dataBase64?: string;
  /** Direct preview URL (data/blob/http) when no base64 payload is stored. */
  src?: string;
  width?: number;
  height?: number;
}
export interface MessageView {
  role: "user" | "assistant" | "system" | "error" | "paused";
  text: string;
  reasoning?: string;
  tools: ToolView[];
  images?: MessageImageView[];
  model?: string;
  usage?: string;
  /** Stable machine error code from the journal or daemon API. */
  errorCode?: string;
  /** Expandable technical error details, hidden by default. */
  details?: string;
  /** Structured pause reason for a resumable turn. */
  pauseReason?: string;
  /** Step budget reached when a turn paused. */
  stepLimit?: number;
  /** True while this assistant bubble is receiving live deltas. */
  streaming?: boolean;
}
export interface DiffLineView {
  marker: string;
  text: string;
  oldLine: number | null;
  newLine: number | null;
}
export interface SessionRow {
  id: string;
  parent_id?: string;
  title: string;
  status: string;
  model: string;
  last_seq: number;
  cwd?: string;
  updated_at?: string;
}
export interface AgentView {
  id: string;
  role: string;
  model: string;
  state: string;
  detail: string;
  worktree?: string;
  ok?: boolean;
  parent?: string;
}
export interface SwarmMessageView {
  seq: number;
  from: string;
  to: string;
  text: string;
}
export interface ScheduleJob {
  id: string;
  title?: string;
  description?: string;
  cron: string;
  human_schedule?: string;
  prompt: string;
  cwd: string;
  model: string;
  enabled: boolean;
  last_run?: string;
  next_run?: string;
  last_status?: string;
}
export interface McpServer {
  name: string;
  command: string;
  scope: string;
  project?: string;
  enabled: boolean;
  transport?: "stdio" | "streamable_http" | "sse";
  url?: string | null;
  auth_mode?: "none" | "bearer" | "headers" | "oauth";
  has_auth?: boolean;
  status?: string;
  builtin?: boolean;
  description?: string | null;
}
export type ThemeId =
  | "dark"
  | "light"
  | "tokyo-night"
  | "catppuccin-mocha"
  | "gruvbox-dark"
  | "nord"
  | "dracula"
  | "solarized-light"
  | "system";

export interface DiscoveredRepo {
  name: string;
  path: string;
  relative_path: string;
  branch?: string | null;
  dirty: boolean;
  is_root: boolean;
}

export interface GitBranchInfo {
  name: string;
  current: boolean;
  remote: boolean;
}

export interface GitBranchesSummary {
  cwd: string;
  current?: string | null;
  dirty: boolean;
  branches: GitBranchInfo[];
}

export interface SystemInfo {
  version?: string;
  os?: string;
  arch?: string;
  target?: string;
  commit?: string;
  runtime?: string;
  daemon?: string;
  tauri?: string;
}

export interface DiscoveredEnvironment {
  id: string;
  name: string;
  kind: "local" | "wsl" | "ssh" | "remote_profile";
  host?: string | null;
  user?: string | null;
  port?: number | null;
  identity_file?: string | null;
  distro?: string | null;
  source: string;
}

export interface ArtifactEntry {
  id: string;
  title: string;
  kind: "html" | "svg" | "mermaid" | "markdown" | "code";
  language?: string;
  content: string;
  version: number;
  createdAt: number;
}

export interface UpdateStatus {
  status: "disabled" | "up_to_date" | "update_available" | "unavailable";
  current_version: string;
  channel?: "stable" | "rc" | string;
  latest_version?: string | null;
  update_available: boolean;
  release_url?: string | null;
  notes_summary?: string | null;
  notes?: string | null;
  asset_name?: string | null;
  asset_url?: string | null;
  checked_at_epoch_secs?: number;
  error?: string | null;
}

export interface UpdateProgress {
  phase: "idle" | "checking" | "downloading" | "ready_to_restart" | "error" | string;
  percent: number;
  path?: string | null;
  error?: string | null;
  latest_version?: string | null;
  current_version?: string;
  channel?: string;
}

export type PermissionMode = "ask" | "plan" | "auto-edit" | "swarm-auto";
export type ReasoningEffort = "low" | "medium" | "high" | "max" | "ultra";
export type OrchestratorMode = "auto" | "manual";
export type SettingsSection =
  | "general"
  | "appearance"
  | "providers"
  | "models"
  | "mcp"
  | "plugins"
  | "skills"
  | "connectors"
  | "automations"
  | "telemetry"
  | "updates"
  | "shortcuts"
  | "about";

/** Canonical union lists used to validate `dataset`/`localStorage` boundaries. */
export const PERMISSION_MODES: readonly PermissionMode[] = ["ask", "plan", "auto-edit", "swarm-auto"];
export const REASONING_EFFORTS: readonly ReasoningEffort[] = ["low", "medium", "high", "max", "ultra"];
export const ORCHESTRATOR_MODES: readonly OrchestratorMode[] = ["auto", "manual"];
export const SETTINGS_SECTIONS: readonly SettingsSection[] = [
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
];

function inUnion<T extends string>(value: unknown, allowed: readonly T[]): value is T {
  return typeof value === "string" && allowed.includes(value as T);
}

/** Validate an arbitrary string (dataset attribute, stored key) as PermissionMode. */
export function isPermissionMode(value: unknown): value is PermissionMode {
  return inUnion(value, PERMISSION_MODES);
}

/** Validate an arbitrary string (dataset attribute, stored key) as ReasoningEffort. */
export function isReasoningEffort(value: unknown): value is ReasoningEffort {
  return inUnion(value, REASONING_EFFORTS);
}

/** Validate an arbitrary string (dataset attribute, stored key) as OrchestratorMode. */
export function isOrchestratorMode(value: unknown): value is OrchestratorMode {
  return inUnion(value, ORCHESTRATOR_MODES);
}

/** Validate an arbitrary `data-settings` value as a known SettingsSection. */
export function isSettingsSection(value: unknown): value is SettingsSection {
  return inUnion(value, SETTINGS_SECTIONS);
}

export interface WorkspaceEntry {
  path: string;
  name: string;
  pinned: boolean;
  lastUsed: number;
}
export interface Attachment {
  name: string;
  path: string;
  kind: "file" | "image";
  mimeType?: string;
  dataBase64?: string;
  width?: number;
  height?: number;
  sizeBytes?: number;
}
export interface QueuedPrompt {
  id: string;
  text: string;
  kind: "follow-up" | "steer";
  /** Originating session for busy-retry entries; other sessions must not drain it. */
  sessionId?: string;
}

/** Cumulative token usage and estimated spend reconstructed from the journal. */
export interface SessionSpendView {
  input_tokens: number;
  output_tokens: number;
  cached_input_tokens: number;
  estimated_cost_usd: number;
}

export interface WorkspaceBaselineView {
  git: boolean;
  branch?: string;
  head?: string;
  head_ref?: string;
  dirty_files: string[];
  dirty_paths_truncated?: boolean;
  dirty_state_known?: boolean;
}

export interface UiState {
  cwd: string;
  branch: string;
  daemon: string;
  version: string;
  daemonOnline: boolean;
  daemonConnecting: boolean;
  locale: Locale;
  session: string | null;
  sessionSummary: Json | null;
  /** Workspace baseline captured once at the session's first local turn. */
  workspaceBaseline: WorkspaceBaselineView | null;
  /** Cumulative journal-reconstructed spend of the active session, when known. */
  sessionSpend: SessionSpendView | null;
  sessionStatus: string;
  /** Verification state of the latest turn: not_checked, passed, or failed. */
  verificationStatus: string;
  /** Bounded verification check outcomes from the latest attempt. */
  verificationChecks: VerificationCheckView[];
  title: string;
  model: string;
  models: Json[];
  modelProfiles: Json[];
  providers: Json[];
  providerManage: Json[];
  providerCatalog: Json[];
  presets: Json[];
  sessions: SessionRow[];
  messages: MessageView[];
  events: Json[];
  lastSeq: number;
  selectionEpoch: number;
  pending: boolean;
  creating: boolean;
  diff: DiffLineView[];
  diffMode: "unified" | "split";
  diffCall: string | null;
  diffPath: string | null;
  diffFilter: string;
  extensions: Json | null;
  pluginsRuntime: Json | null;
  /** Selected tab inside Plugins & Skills. */
  pluginsTab: "plugins" | "skills";
  settingsSection: SettingsSection;
  settingsHubOpen: boolean;
  automationsStudioOpen: boolean;
  automationSuggestions: Json[];
  automationDraft: Json | null;
  telemetrySummary: Json | null;
  telemetryOtlpEndpoint: string;
  telemetryEnabled: boolean;
  crashReportsEnabled: boolean;
  systemInfo: SystemInfo | null;
  swarm: Json | null;
  swarmRuns: Json[];
  orchestratorMode: OrchestratorMode;
  swarmRoleOverrides: Record<string, string>;
  schedules: ScheduleJob[];
  mcp: McpServer[];
  mcpRuntime: Json | null;
  /** Live connected MCP servers and tools for the active session. */
  sessionMcp: Json | null;
  /** Optional advanced per-session options for the next createSession call. */
  sessionRuntimeMode: string;
  sessionSystemPromptAppend: string;
  sessionMaxSteps: number | null;
  sessionMaxTokens: number | null;
  sessionTrustMcp: boolean;
  sessionMcpServers: Json[];
  /** Optional per-turn overrides for submitPromptText. */
  turnMaxSteps: number | null;
  turnMaxTokens: number | null;
  turnModel: string;
  memory: Json[];
  /** Memory-page filter query. */
  memoryFilter: string;
  /** Git-tracked + non-ignored workspace files for `@` mentions. */
  workspaceFiles: string[];
  sideTab: string;
  inspector: string;
  polling: boolean;
  loadingMemory: boolean;
  terminalTab: "pty" | "log";
  theme: ThemeId;
  diagnosticsEnabled: boolean;
  maxAgentSteps: number;
  updateCheckEnabled: boolean;
  updateChannel: "stable" | "preview" | "rc";
  updateAutoDownload: boolean;
  onboardingCompleted: boolean;
  updateStatus: UpdateStatus | null;
  updateProgress: UpdateProgress | null;
  /** True once the verified update asset is staged and ready to install. */
  updateReady: boolean;
  /** Local path of the staged verified update asset. */
  updateStagedPath: string;
  discoveredRepos: DiscoveredRepo[];
  selectedRepoPath: string | null;
  discoveredEnvironments: DiscoveredEnvironment[];
  activeEnvironmentId: string;
  artifacts: ArtifactEntry[];
  activeArtifactId: string | null;
  artifactsOpen: boolean;
  permissionMode: PermissionMode;
  reasoning: ReasoningEffort;
  workspaces: WorkspaceEntry[];
  attachments: Attachment[];
  queuedPrompt: string | null;
  queuedPrompts: QueuedPrompt[];
  commandSelection: number;
  approval: Json | null;
  approvalInspect: boolean;
  formal: boolean;
  activeView: ShellView;
  activity: "idle" | "thinking" | "working" | "swarm" | "success" | "error";
  /** Models-page catalog search text (kept in state so re-renders preserve it). */
  modelCatalogFilter: string;
  /** Models-page "ready only" filter toggle. */
  modelCatalogReadyOnly: boolean;
  /** Provider wizard catalog search text. */
  providerCatalogFilter: string;
  /** Detected loopback local model servers from the daemon probe. */
  providerLocalServers: Json[];
  /** Provider wizard step (1 = pick provider, 2 = key + connect/test). */
  providerWizardStep: number;
  /** Provider selected in step 2. */
  providerWizardSelected: string;
  /** Last connect/test result rendered in the wizard. */
  providerConnectTest: Json | null;
  /** Whether the Advanced / Manual Edit section is expanded. */
  providerWizardAdvanced: boolean;
  /** Active vertical workbench packs discovered from the daemon. */
  verticalPacks: Json[];
  /** Active vertical pack for the current session, when enabled. */
  activeVertical: Json | null;
  /** Active vertical mode for the current session. */
  activeVerticalMode: Json | null;
  /** Cached declarative panel payloads keyed by panel id. */
  verticalPanelData: Record<string, { data?: Json; error?: string; loading?: boolean }>;
  /** Evaluated status pills for the active vertical pack. */
  verticalStatusPills: Json[];
  /** Fail-closed status pill payload error for the active vertical pack. */
  verticalStatusPillsError: string;
  /** Pack-scoped settings entries for the active vertical pack. */
  verticalSettings: Json[];
  /** Fail-closed settings payload error for the active vertical pack. */
  verticalSettingsError: string;
  /** Per-session notes for the active session. */
  sessionNotes: Json[];
  /** Last per-session notes load error, when present. */
  sessionNotesError: string;
  /** Monotonic counter used to drop stale async view renders (anti-race guard). */
  viewSequence: number;
}
