// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Workspace, git repository and environment discovery, memory, schedules,
//! MCP, extensions and automation-draft actions.

import { open } from "@tauri-apps/plugin-dialog";
import { apiGet, apiPost, isTauri, selectWorkspace } from "../api/client";
import { openImporterModal } from "../components/importer-modal";
import { t } from "../i18n";
import { modelWithEffort, workspaceName, type Json } from "../lib/format";
import { rememberWorkspace, state } from "./store";
import { el, hooks, syncWindowTitle } from "./actions-context";
import { refreshCatalog } from "./actions-settings";
import { newDraft, switchSession } from "./actions-session";
import type { DiscoveredEnvironment, DiscoveredRepo, ScheduleJob } from "./types";

type UiMcp = UiStateAlias;
type UiStateAlias = {
  name: string;
  command: string;
  scope: string;
  project?: string;
  enabled: boolean;
};

export async function openWorkspace(path: string): Promise<void> {
  try {
    const info = await selectWorkspace(path);
    state.cwd = String(info.cwd ?? path);
    state.branch = String(info.branch ?? "main");
    el("#branch")!.textContent = state.branch;
    el("#workspace-name")!.textContent = workspaceName(state.cwd);
    el("#workspace-path")!.textContent = state.cwd;
    rememberWorkspace(state.cwd);
    hooks.renderWorkspaceTabs();
    const menu = el("#workspace-menu");
    if (menu) menu.hidden = true;
    syncWindowTitle();
    newDraft();
    await refreshCatalog();
    await fetchWorkspaceRepos(state.cwd);
  } catch (error) {
    hooks.toast(`workspace failed: ${String(error)}`);
  }
}

export async function pickWorkspace(): Promise<void> {
  if (!isTauri()) {
    hooks.showManualPath();
    return;
  }
  try {
    const selected = await open({ directory: true, multiple: false, title: "Open a workspace" });
    if (typeof selected === "string" && selected) await openWorkspace(selected);
  } catch (error) {
    hooks.toast(`folder picker failed: ${String(error)}`);
  }
}

/**
 * Scan the workspace for child git repositories. Multi-repo parent folders
 * show the selected/first child repo's branch instead of "not a git repo".
 */
export async function fetchWorkspaceRepos(cwd = state.cwd): Promise<void> {
  if (!cwd) {
    state.discoveredRepos = [];
    state.selectedRepoPath = null;
    return;
  }
  try {
    const res = await apiGet<WorkspaceGitSummaryLike>(`/api/v1/git/repos?cwd=${encodeURIComponent(cwd)}`);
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
  hooks.renderWorkspaceTabs();
  hooks.toast(`repo · ${repo.name}`);
}

export async function fetchEnvironments(): Promise<void> {
  try {
    const res = await apiGet<DiscoveredEnvironment[] | { environments?: DiscoveredEnvironment[] }>(
      "/api/v1/environments",
    );
    state.discoveredEnvironments = Array.isArray(res) ? res : (res.environments ?? []);
    if (state.sideTab === "settings") hooks.renderSidePanel();
  } catch {
    // Retry on next visit.
  }
}

export function selectEnvironment(idOrName: string): void {
  const env = state.discoveredEnvironments.find(
    (item) => item.id === idOrName || item.name === idOrName,
  );
  if (!env) {
    hooks.toast(`environment not found · ${idOrName}`);
    return;
  }
  state.activeEnvironmentId = env.id;
  localStorage.setItem("fcode-environment", env.id);
  hooks.renderSidePanel();
  hooks.renderChat();
  hooks.toast(`environment · ${env.name}`);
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
    const servers = await apiGet<{ servers: UiMcp[] }>("/api/v1/mcp");
    state.mcp = servers.servers ?? [];
    if (state.sideTab === "mcp" || state.sideTab === "settings") hooks.renderSidePanel();
  } catch {
    // Retry on next visit.
  }
}

export async function loadExtensions(): Promise<void> {
  try {
    const [ext, runtime] = await Promise.all([
      apiGet<Json>(`/api/v1/extensions?cwd=${encodeURIComponent(state.cwd)}`),
      apiGet<Json>("/api/v1/plugins").catch(() => null),
    ]);
    state.extensions = ext;
    if (runtime) state.pluginsRuntime = runtime;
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
  if (command === "/plugins") {
    state.sideTab = "settings";
    state.settingsSection = "plugins";
    await loadExtensions();
    hooks.openSettingsHub();
    return true;
  }
  if (command === "/memory" && arg) {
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
    if (arg) selectEnvironment(arg);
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
