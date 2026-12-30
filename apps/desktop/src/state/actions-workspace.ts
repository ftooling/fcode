// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Workspace, git repository and environment discovery, memory, schedules,
//! MCP, extensions and automation-draft actions.

import { open } from "@tauri-apps/plugin-dialog";
import { apiGet, apiPost, isTauri, selectWorkspace } from "../api/client";
import { openImporterModal } from "../components/importer-modal";
import {
  copyResumeCommand,
  copySessionDetails,
  copySessionId,
  copySessionTranscript,
  openSessionInfo,
} from "../components/session-info";
import { t } from "../i18n";
import { displayWorkspacePath, modelWithEffort, workspaceName, type Json } from "../lib/format";
import {
  selectionQueue,
  type SelectionContext,
  type SelectionTaskOptions,
} from "../lib/selection-queue";
import { openRemoteBrowserModal } from "../ui/remote-browser";
import { dismissWorkspace, rememberWorkspace, state } from "./store";
import { el, hooks, syncWindowTitle } from "./actions-context";
import { refreshCatalog } from "./actions-settings";
import {
  newDraft,
  refreshSessionMcp,
  switchSession,
  syncSelectedRepoToDaemon,
  type NewDraftOptions,
} from "./actions-session";
import {
  parseWorkspaceEnvironment,
  remoteWorkspacePath,
  wslUncPath,
} from "./environments";
import type { DiscoveredEnvironment, DiscoveredRepo, GitBranchesSummary, ScheduleJob } from "./types";

type UiMcp = UiStateAlias;
type UiStateAlias = {
  name: string;
  command: string;
  scope: string;
  project?: string;
  enabled: boolean;
};

let workspaceSelectionTail: Promise<unknown> = Promise.resolve();
let workspaceWriteSerial = 0;
let lastNativeWorkspaceWrite: { token: number } | null = null;

interface ResolvedWorkspaceSelection {
  info: Json | null;
  token: number | null;
}

function selectWorkspaceWhenCurrent(
  resolvedPath: string,
  context: SelectionContext,
): Promise<ResolvedWorkspaceSelection> {
  const previous = workspaceSelectionTail;
  const pending = previous.catch(() => undefined).then(async () => {
    if (context.cancelled()) return { info: null, token: null };
    const token = ++workspaceWriteSerial;
    const info = await selectWorkspace(resolvedPath);
    lastNativeWorkspaceWrite = { token };
    return { info, token };
  });
  workspaceSelectionTail = pending.catch(() => undefined);
  return pending;
}

/**
 * Restore the native workspace after a cancelled task already committed a
 * resolution. Skip the restore when a newer workspace write now owns it.
 */
async function reconcileUncommittedWorkspace(
  token: number | null,
  previousWorkspace: string,
): Promise<void> {
  if (token === null) return;
  const previous = workspaceSelectionTail;
  const pending = previous.catch(() => undefined).then(async () => {
    if (lastNativeWorkspaceWrite?.token !== token) return;
    const target = previousWorkspace || state.cwd;
    if (!target) return;
    await selectWorkspace(target);
    lastNativeWorkspaceWrite = { token: ++workspaceWriteSerial };
  });
  workspaceSelectionTail = pending.catch(() => undefined);
  await pending.catch(() => undefined);
}

interface WorkspaceRefreshTarget {
  cwd: string;
  envId: string;
  isSsh: boolean;
}

export async function openWorkspace(path: string, options: NewDraftOptions = {}): Promise<void> {
  const source = options.selectionSource ?? (options.preserveSelectionEpoch ? "startup" : "user");
  const taskOptions: SelectionTaskOptions = {
    scope: ["workspace", "environment", "session"],
    guard: options.guard,
  };
  const task = (context: SelectionContext) => openWorkspaceTask(path, options, context);
  const target = source === "startup"
    ? await selectionQueue.runStartup(taskOptions, task)
    : await selectionQueue.runUser(taskOptions, task);
  if (target) void refreshWorkspaceAfterCommit(target);
}

async function refreshWorkspaceAfterCommit(target: WorkspaceRefreshTarget): Promise<void> {
  try {
    await refreshCatalog();
    await loadWorkspaceFiles({ cwd: target.cwd, envId: target.envId });
    if (!target.isSsh) {
      await fetchWorkspaceRepos(target.cwd, { onlyIfCurrent: true, envId: target.envId });
    }
  } catch {
    // Refreshes are best effort and never block selection changes.
  }
}

async function openWorkspaceTask(
  path: string,
  options: NewDraftOptions,
  context: SelectionContext,
): Promise<WorkspaceRefreshTarget | null> {
  const epochAtStart = state.selectionEpoch;
  const workspaceBefore = state.cwd;
  let committed = false;
  let nativeWriteToken: number | null = null;
  const scoped: SelectionContext = {
    source: context.source,
    scopes: context.scopes,
    cancelled: () =>
      context.cancelled() || (!committed && state.selectionEpoch !== epochAtStart),
  };
  try {
    if (scoped.cancelled()) return null;
    let parsed = parseWorkspaceEnvironment(path);
    const activeRemote = activeRemoteEnvironment();
    if (!parsed.isRemote && path.startsWith("/") && activeRemote) {
      parsed = parseWorkspaceEnvironment(
        remoteWorkspacePath(activeRemote.id, activeRemote.name, path, isTauri()),
      );
    }
    const envId = parsed.isRemote ? parsed.envId : "local";

    let resolvedPath = parsed.rawPath;
    let branchHint = "main";
    let isSsh = false;
    if (parsed.kind === "wsl") {
      branchHint = `wsl:${parsed.name}`;
      resolvedPath = isTauri()
        ? wslUncPath(parsed.name, parsed.posixPath)
        : `wsl://${parsed.name}${parsed.posixPath === "/" ? "" : parsed.posixPath}`;
    } else if (parsed.kind === "ssh") {
      isSsh = true;
      branchHint = `ssh:${parsed.name}`;
      resolvedPath = `ssh://${parsed.name}${parsed.posixPath === "/" ? "" : parsed.posixPath}`;
    }

    // Resolve the workspace first; environment and session changes are only
    // applied after every await has passed a cancellation checkpoint.
    let info: Json | null = { cwd: resolvedPath, branch: branchHint };
    if (!isSsh) {
      const selection = await selectWorkspaceWhenCurrent(resolvedPath, scoped);
      nativeWriteToken = selection.token;
      if (scoped.cancelled() || !selection.info) {
        await reconcileUncommittedWorkspace(nativeWriteToken, workspaceBefore);
        return null;
      }
      info = selection.info;
    }

    // Opening a project always syncs the active environment to the project's
    // own environment (local, WSL distro, or SSH host).
    await syncActiveEnvironmentId(envId, {
      toastError: false,
      context: scoped,
      deferApply: true,
    });
    if (scoped.cancelled()) {
      await reconcileUncommittedWorkspace(nativeWriteToken, workspaceBefore);
      return null;
    }

    state.cwd = String(info.cwd ?? resolvedPath);
    state.branch = String(info.branch ?? branchHint);
    el("#branch")!.textContent = state.branch;
    el("#workspace-name")!.textContent = workspaceName(state.cwd);
    el("#workspace-path")!.textContent = displayWorkspacePath(state.cwd);
    const prompt = el<HTMLTextAreaElement>("#prompt");
    if (prompt) prompt.placeholder = t("composer.placeholder", { name: workspaceName(state.cwd) || "fcode" });
    rememberWorkspace(state.cwd);
    hooks.renderWorkspaceTabs();
    const menu = el("#workspace-menu");
    if (menu) menu.hidden = true;
    syncWindowTitle();
    committed = true;
    nativeWriteToken = null;
    newDraft({ ...options, fromSelectionTask: true });
    return {
      cwd: state.cwd,
      envId: state.activeEnvironmentId || "local",
      isSsh,
    };
  } catch (error) {
    await reconcileUncommittedWorkspace(nativeWriteToken, workspaceBefore);
    if (!scoped.cancelled()) hooks.toast(`workspace failed: ${String(error)}`);
    return null;
  }
}

/** Resolve the active WSL/SSH environment, including a stored id before discovery. */
function activeRemoteEnvironment(): DiscoveredEnvironment | null {
  const id = state.activeEnvironmentId;
  const discovered = state.discoveredEnvironments.find((item) => item.id === id);
  if (discovered) {
    if (discovered.kind === "wsl" || discovered.kind === "ssh") return discovered;
    if (discovered.kind !== "remote_profile") return null;
  }
  return synthesizeEnvironment(id);
}

function synthesizeEnvironment(id: string): DiscoveredEnvironment | null {
  if (!id || id === "local") {
    return {
      id: "local",
      name: t("env.local"),
      kind: "local",
      source: "local",
    };
  }
  const prefix = id.split(":")[0];
  if (prefix !== "wsl" && prefix !== "ssh") return null;
  const name = id.slice(prefix.length + 1) || id;
  return {
    id,
    name,
    kind: prefix === "wsl" ? "wsl" : "ssh",
    distro: prefix === "wsl" ? name : null,
    host: prefix === "ssh" ? name : null,
    source: "stored",
  };
}

interface SyncEnvironmentOptions {
  toastError?: boolean;
  context?: SelectionContext;
  /** Apply the UI labels before awaiting the daemon (explicit user pick). */
  applyBeforeSync?: boolean;
  /** Force UI mutation to wait for the daemon synchronizations. */
  deferApply?: boolean;
}

function scopeContextToEpoch(context: SelectionContext, epoch: number): SelectionContext {
  return {
    source: context.source,
    scopes: context.scopes,
    cancelled: () => context.cancelled() || state.selectionEpoch !== epoch,
  };
}

interface EnvironmentIntent {
  serial: number;
  id: string;
  isCancelled: () => boolean;
  /** True once this intent applied its selection to UI/state. */
  committed: boolean;
}

const MAX_ENVIRONMENT_INTENTS = 32;
const environmentIntents: EnvironmentIntent[] = [];
let environmentIntentSerial = 0;

/**
 * Return the newest environment intent whose selection was not cancelled
 * before commit. A committed intent stays authoritative after a later epoch
 * change invalidates its predicate.
 */
function latestActiveEnvironmentIntent(): EnvironmentIntent | null {
  for (let index = environmentIntents.length - 1; index >= 0; index -= 1) {
    const candidate = environmentIntents[index];
    if (candidate && (candidate.committed || !candidate.isCancelled())) return candidate;
  }
  return null;
}

/**
 * After a cancelled sync already wrote the daemon, restore the daemon to the
 * winning selection. Re-check after each write so a newer choice is never
 * overwritten by a stale reconciliation.
 */
async function reconcileCancelledEnvironmentWrite(
  intent: EnvironmentIntent,
): Promise<void> {
  let lastPostedId = intent.id;
  for (let attempt = 0; attempt < 8; attempt += 1) {
    const latest = latestActiveEnvironmentIntent();
    const winningId = latest && latest.serial > intent.serial
      ? latest.id
      : ((state.activeEnvironmentId || "local").trim() || "local");
    if (winningId === lastPostedId) return;
    try {
      await apiPost("/api/v1/environments/active", { id: winningId });
    } catch {
      return;
    }
    lastPostedId = winningId;
  }
}

/** Sync the daemon + UI labels to one environment id (without opening a browser). */
async function syncActiveEnvironmentId(
  id: string,
  options: SyncEnvironmentOptions = {},
): Promise<DiscoveredEnvironment | null> {
  const normalized = id.trim() || "local";
  const env =
    state.discoveredEnvironments.find((item) => item.id === normalized) ??
    synthesizeEnvironment(normalized);
  const targetId = env?.id ?? normalized;
  const context = options.context;
  const cancelled = () => Boolean(context?.cancelled());
  if (cancelled()) return null;
  const sessionAtStart = state.session;
  const intent: EnvironmentIntent = {
    serial: ++environmentIntentSerial,
    id: targetId,
    isCancelled: () => cancelled(),
    committed: false,
  };
  environmentIntents.push(intent);
  if (environmentIntents.length > MAX_ENVIRONMENT_INTENTS) {
    environmentIntents.splice(0, environmentIntents.length - MAX_ENVIRONMENT_INTENTS);
  }
  const applyState = () => {
    state.activeEnvironmentId = targetId;
    try {
      localStorage.setItem("fcode-environment", targetId);
    } catch {
      // Storage can be unavailable in hardened webviews.
    }
    if (env && !state.discoveredEnvironments.some((item) => item.id === env.id)) {
      state.discoveredEnvironments = [...state.discoveredEnvironments, env];
    }
    intent.committed = true;
    hooks.renderChat();
    hooks.renderSidePanel();
  };
  const applyEarly = Boolean(options.applyBeforeSync) && !options.deferApply;
  if (applyEarly) applyState();
  let activeWriteCompleted = false;
  try {
    await apiPost("/api/v1/environments/active", { id: targetId });
    activeWriteCompleted = true;
    if (!cancelled() && sessionAtStart && state.session === sessionAtStart) {
      await apiPost(`/api/v1/sessions/${sessionAtStart}/environment`, {
        environment_id: targetId,
      });
    }
  } catch (error) {
    if (options.toastError !== false && !cancelled()) {
      hooks.toast(`environment sync failed: ${String(error)}`);
    }
  }
  if (cancelled()) {
    if (activeWriteCompleted) await reconcileCancelledEnvironmentWrite(intent);
    return null;
  }
  if (!applyEarly) applyState();
  hooks.renderChat();
  hooks.renderSidePanel();
  return env;
}

/** Sync the active environment to the workspace path (used on boot). */
export async function syncEnvironmentForWorkspace(path: string): Promise<void> {
  await selectionQueue.runStartup({ scope: "environment" }, async (context) => {
    const scoped = scopeContextToEpoch(context, state.selectionEpoch);
    if (scoped.cancelled()) return;
    const parsed = parseWorkspaceEnvironment(path);
    await syncActiveEnvironmentId(parsed.isRemote ? parsed.envId : "local", {
      toastError: false,
      context: scoped,
      deferApply: true,
    });
  });
}

export async function pickWorkspace(): Promise<void> {
  const remote = activeRemoteEnvironment();
  if (remote) {
    openRemoteBrowserModal(remote, {
      onSelect: (path) => openWorkspace(path),
      onError: (error) => hooks.toast(`remote browse failed: ${String(error)}`),
    });
    return;
  }
  if (!isTauri()) {
    hooks.showManualPath();
    return;
  }
  try {
    const selected = await open({ directory: true, multiple: false, title: t("workspace.switcher.open") });
    if (typeof selected === "string" && selected) await openWorkspace(selected);
  } catch (error) {
    hooks.toast(`folder picker failed: ${String(error)}`);
  }
}

/**
 * Scan the workspace for child git repositories. Multi-repo parent folders
 * show the selected/first child repo's branch instead of "not a git repo".
 */
export async function fetchWorkspaceRepos(
  cwd = state.cwd,
  options: { onlyIfCurrent?: boolean; envId?: string } = {},
): Promise<void> {
  if (!cwd) {
    if (!options.onlyIfCurrent) {
      state.discoveredRepos = [];
      state.selectedRepoPath = null;
    }
    return;
  }
  const stillCurrent = () =>
    !options.onlyIfCurrent ||
    (state.cwd === cwd &&
      (!options.envId || (state.activeEnvironmentId || "local") === options.envId));
  try {
    const res = await apiGet<WorkspaceGitSummaryLike>(`/api/v1/git/repos?cwd=${encodeURIComponent(cwd)}`);
    if (!stillCurrent()) return;
    const repos = Array.isArray(res.repos) ? res.repos : [];
    state.discoveredRepos = repos;
    if (repos.length > 0) {
      const selected =
        repos.find((repo) => String(repo.path) === state.selectedRepoPath) ??
        repos.find((repo) => repo.is_root) ??
        repos[0]!;
      state.selectedRepoPath = String(selected.path);
      if (selected.branch) {
        state.branch = String(selected.branch);
        const branchEl = el("#branch");
        if (branchEl) branchEl.textContent = state.branch;
      }
    } else {
      state.selectedRepoPath = null;
    }
    if (hooks) {
      hooks.renderChat();
      hooks.renderSidePanel();
    }
  } catch {
    // Keep the previous discovery list under offline or older daemons.
  }
}

interface WorkspaceGitSummaryLike {
  repos?: DiscoveredRepo[];
}

/** Focus one of the discovered child repositories in the workspace header. */
export function selectRepo(path: string): void {
  const repo = state.discoveredRepos.find((item) => String(item.path) === path);
  if (!repo) return;
  state.selectedRepoPath = String(repo.path);
  if (repo.branch) {
    state.branch = String(repo.branch);
    const branchEl = el("#branch");
    if (branchEl) branchEl.textContent = state.branch;
  }
  void syncSelectedRepoToDaemon();
  hooks.renderWorkspaceTabs();
  hooks.toast(`repo · ${repo.name}`);
}

/** Resolve the git repository cwd the branch picker should operate on. */
export function activeRepoCwd(): string {
  if (state.selectedRepoPath) return state.selectedRepoPath;
  const rootRepo = state.discoveredRepos.find((repo) => repo.is_root);
  if (rootRepo) return String(rootRepo.path);
  return state.cwd;
}

/** Fetch local/remote git branches for a repository (defaults to the active repo). */
export async function fetchGitBranches(cwd = activeRepoCwd()): Promise<GitBranchesSummary | null> {
  if (!cwd) return null;
  try {
    return await apiGet<GitBranchesSummary>(
      `/api/v1/git/branches?cwd=${encodeURIComponent(cwd)}`,
    );
  } catch (error) {
    hooks.toast(t("repos.branchesFailed", { error: String(error) }));
    return null;
  }
}

/** Switch to (or create) a git branch and refresh the workspace header. */
export async function switchGitBranch(
  branch: string,
  options: { create?: boolean; cwd?: string } = {},
): Promise<GitBranchesSummary | null> {
  const cwd = options.cwd ?? activeRepoCwd();
  const name = String(branch ?? "").trim();
  if (!cwd || !name) return null;
  try {
    const result = await apiPost<GitBranchesSummary>("/api/v1/git/branches/switch", {
      cwd,
      branch: name,
      create: Boolean(options.create),
    });
    state.branch = String(result.current ?? name);
    const repo = state.discoveredRepos.find((item) => String(item.path) === cwd);
    if (repo) repo.branch = state.branch;
    hooks.renderChat();
    hooks.toast(
      options.create
        ? t("repos.createdBranch", { branch: state.branch })
        : t("repos.switchedBranch", { branch: state.branch }),
    );
    return result;
  } catch (error) {
    hooks.toast(t("repos.switchFailed", { error: String(error) }));
    return null;
  }
}

/** Remove a project from the sidebar workspace list without deleting any files. */
export function removeProjectFromWorkspaceList(path: string): void {
  const clean = String(path ?? "").trim();
  if (!clean) return;
  dismissWorkspace(clean);
  hooks.renderChat();
  hooks.renderSidePanel();
  hooks.toast(t("project.removed", { project: workspaceName(clean) || clean }));
}

/** Re-discover repositories and sessions for a project. */
export async function refreshProject(path: string): Promise<void> {
  const target = String(path ?? "").trim() || state.cwd;
  await fetchWorkspaceRepos(target);
  await refreshCatalog();
  hooks.renderChat();
  hooks.toast(t("project.refreshed"));
}

export async function fetchEnvironments(): Promise<void> {
  try {
    const res = await apiGet<DiscoveredEnvironment[] | { environments?: DiscoveredEnvironment[] }>(
      "/api/v1/environments",
    );
    const discovered = Array.isArray(res) ? res : (res.environments ?? []);
    state.discoveredEnvironments = discovered;
    // Ensure the active id is always representable even before discovery.
    const active = state.activeEnvironmentId || "local";
    if (!discovered.some((item) => item.id === active)) {
      const synthesized = synthesizeEnvironment(active);
      if (synthesized) state.discoveredEnvironments = [...discovered, synthesized];
    }
    hooks.renderChat();
    hooks.renderSidePanel();
  } catch {
    // Retry on next visit.
  }
}

export async function selectEnvironment(idOrName: string): Promise<void> {
  await selectionQueue.runUser({ scope: "environment" }, async (context) => {
    if (context.cancelled()) return;
    const query = String(idOrName ?? "").trim();
    const env =
      state.discoveredEnvironments.find((item) => item.id === query || item.name === query) ??
      synthesizeEnvironment(query);
    if (!env) {
      hooks.toast(`environment not found · ${idOrName}`);
      return;
    }
    const synced = await syncActiveEnvironmentId(env.id, {
      context,
      applyBeforeSync: true,
    });
    if (!synced || context.cancelled()) return;
    hooks.toast(`environment · ${env.name}`);

    if (env.kind === "wsl" || env.kind === "ssh") {
      openRemoteBrowserModal(env, {
        onSelect: (path) => openWorkspace(path),
        onError: (error) => hooks.toast(`remote browse failed: ${String(error)}`),
      });
    }
  });
}

/** Refresh the git-tracked file list used by the composer `@` mention picker. */
export async function loadWorkspaceFiles(
  target?: { cwd?: string; envId?: string },
): Promise<void> {
  const cwd = target?.cwd ?? state.cwd;
  const envId = target?.envId ?? (state.activeEnvironmentId || "local");
  const scoped = Boolean(target);
  if (!cwd) {
    if (!scoped) state.workspaceFiles = [];
    return;
  }
  const stillCurrent = () =>
    !scoped ||
    (state.cwd === cwd && (state.activeEnvironmentId || "local") === envId);
  if (!stillCurrent()) return;
  try {
    await apiPost("/api/v1/workspaces/authorize", { cwd, environment_id: envId });
  } catch {
    // Older daemons do not require explicit workspace authorization.
  }
  if (!stillCurrent()) return;
  try {
    const res = await apiGet<{ files?: string[] }>(
      `/api/v1/files?cwd=${encodeURIComponent(cwd)}&environment_id=${encodeURIComponent(envId)}&limit=5000`,
    );
    if (stillCurrent() && Array.isArray(res.files)) {
      state.workspaceFiles = res.files.map(String);
    }
  } catch {
    // Keep the previous list when the daemon is offline or older.
  }
}

export async function loadMemory(): Promise<void> {
  if (state.loadingMemory) return;
  state.loadingMemory = true;
  try {
    const items = await apiGet<{ items: Json[] }>("/api/v1/memory?layer=semantic&limit=40");
    state.memory = items.items ?? [];
    if (state.inspector === "memory") hooks.renderInspector();
    if (state.sideTab === "memory") hooks.renderSidePanel();
  } catch {
    // Retry on next visit.
  } finally {
    state.loadingMemory = false;
  }
}

export async function refreshSchedules(): Promise<void> {
  try {
    const auto = await apiGet<{ jobs?: ScheduleJob[]; suggestions?: Json[] }>("/api/v1/automations");
    if (Array.isArray(auto.jobs)) {
      state.schedules = auto.jobs;
      if (Array.isArray(auto.suggestions)) state.automationSuggestions = auto.suggestions;
      if (state.sideTab === "schedules") hooks.renderSidePanel();
      if (state.automationsStudioOpen) hooks.openAutomationsStudio();
      return;
    }
  } catch {
    // Fall back cleanly to /api/v1/schedules.
  }
  try {
    const jobs = await apiGet<{ jobs: ScheduleJob[] }>("/api/v1/schedules");
    state.schedules = jobs.jobs ?? [];
    if (state.sideTab === "schedules") hooks.renderSidePanel();
  } catch {
    // Retry on next visit.
  }
}

export async function refreshMcp(): Promise<void> {
  try {
    const [servers, runtime] = await Promise.all([
      apiGet<{ servers: UiMcp[] }>("/api/v1/mcp"),
      apiGet<Json>("/api/v1/mcp/runtime").catch(() => null),
    ]);
    state.mcp = servers.servers ?? [];
    state.mcpRuntime = runtime ?? null;
    if (state.session) await refreshSessionMcp(state.session);
    if (state.sideTab === "mcp" || state.sideTab === "settings") hooks.renderSidePanel();
  } catch {
    // Retry on next visit.
  }
}

export async function loadExtensions(): Promise<void> {
  const envId = state.activeEnvironmentId || "local";
  if (state.cwd) {
    try {
      await apiPost("/api/v1/workspaces/authorize", { cwd: state.cwd, environment_id: envId });
    } catch {
      // Metadata discovery still works if authorization is unavailable.
    }
  }
  try {
    const [ext, runtime, commands] = await Promise.all([
      apiGet<Json>(`/api/v1/extensions?cwd=${encodeURIComponent(state.cwd)}&environment_id=${encodeURIComponent(envId)}`),
      apiGet<Json>("/api/v1/plugins").catch(() => null),
      apiGet<{ commands?: Json[] }>("/api/v1/commands").catch(() => null),
    ]);
    state.extensions = ext;
    if (runtime || commands) {
      const base = runtime && typeof runtime === "object" ? runtime : (state.pluginsRuntime ?? {});
      const merged = Array.isArray(commands?.commands) ? commands.commands : base.commands;
      state.pluginsRuntime = { ...base, commands: Array.isArray(merged) ? merged : [] };
    }
  } catch {
    state.extensions = null;
  }
  if (state.sideTab === "settings") hooks.renderSidePanel();
}

export async function planAutomationNl(
  description: string,
  existingId?: string,
  spawnPlannerSession = false,
): Promise<void> {
  try {
    const res = await apiPost<Json>("/api/v1/automations/plan", {
      description,
      cwd: state.cwd || null,
      model: modelWithEffort(state.model, state.reasoning),
      existing_id: existingId ?? null,
      spawn_planner_session: spawnPlannerSession,
    });
    state.automationDraft = res.draft ?? res;
    if (res.planner_session_id) {
      hooks.closeModal();
      await switchSession(String(res.planner_session_id));
      hooks.toast("Automation planner session started");
      return;
    }
    hooks.openAutomationsStudio();
  } catch (error) {
    hooks.toast(`Automation plan failed: ${String(error)}`);
  }
}

export async function applyAutomationDraftAction(draft: Json, existingId?: string): Promise<void> {
  try {
    await apiPost("/api/v1/automations/apply", { draft, existing_id: existingId ?? null });
    state.automationDraft = null;
    await refreshSchedules();
    hooks.openAutomationsStudio();
    hooks.toast(t("toast.saved", { name: t("automation.title") }));
  } catch (error) {
    hooks.toast(`Apply failed: ${String(error)}`);
  }
}

/** Slash commands owned by the workspace surface. */
export async function handleWorkspaceSlash(command: string, arg: string): Promise<boolean> {
  if (command === "/session") {
    openSessionInfo();
    return true;
  }
  if (command === "/copy") {
    const target = arg.trim().toLowerCase();
    const ok = target === "id"
      ? await copySessionId()
      : target === "resume"
        ? await copyResumeCommand()
        : target === "details"
          ? await copySessionDetails()
          : await copySessionTranscript();
    const message = target === "id"
      ? t("sessionInfo.copiedId")
      : target === "resume"
        ? t("sessionInfo.copiedResume")
        : target === "details"
          ? t("sessionInfo.copiedDetails")
          : t("sessionInfo.copiedTranscript");
    hooks.toast(ok ? message : t("sessionInfo.copyFailed"));
    return true;
  }
  if (command === "/plugins") {
    state.sideTab = "settings";
    state.settingsSection = "plugins";
    await loadExtensions();
    hooks.openSettingsHub();
    return true;
  }
  if (command === "/memory") {
    if (!arg) {
      hooks.toast(t("composer.slash.memory"));
      return true;
    }
    await apiPost("/api/v1/memory", { layer: "semantic", content: arg });
    await loadMemory();
    hooks.toast("remembered in workspace memory");
    return true;
  }
  if (command === "/repos") {
    await fetchWorkspaceRepos(state.cwd);
    hooks.toast(`repos · ${state.discoveredRepos.length} found`);
    return true;
  }
  if (command === "/remote" || command === "/env") {
    await fetchEnvironments();
    if (arg) await selectEnvironment(arg);
    else hooks.toast(`environments · ${state.discoveredEnvironments.length} available`);
    return true;
  }
  if (command === "/setup") {
    state.sideTab = "settings";
    state.settingsSection = "general";
    hooks.openSettingsHub();
    return true;
  }
  if (command === "/import") {
    openImporterModal(hooks.toast);
    return true;
  }
  if (command === "/artifacts") {
    if (state.artifacts.length === 0) {
      hooks.toast("no artifacts captured in this session yet");
      return true;
    }
    state.artifactsOpen = true;
    hooks.renderChat();
    hooks.renderSidePanel();
    hooks.toast(`artifacts · ${state.artifacts.length} captured`);
    return true;
  }
  return false;
}
