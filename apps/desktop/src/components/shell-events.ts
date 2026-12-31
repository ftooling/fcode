// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//! Shell event wiring: mode/repo/env pickers, sidebar tabs, inspector,
//! workspace, model, palette, terminal and global shortcuts.
import { apiDelete, apiPost, openNewWindow, openExternalUrl } from "../api/client";
import type { ApprovalDecision } from "./approval";
import { extractArtifactsFromMarkdown } from "./artifacts-panel";
import { bindChatInteractions } from "./chat";
import { closeCommandPalette, openCommandPalette, renderCommandPalette, runPaletteSelection } from "./command-palette";
import { bindContextMenus, openProjectContextMenu, openSessionContextMenu } from "./context-menus";
import { renderModelMenuMarkup } from "./composer";
import { bindModalInteractions, handleSharedFormSubmit, handleSharedShellAction, openUpdaterModalDialog, openWizardDialog, renderInspectorView } from "./inspector-and-admin";
import { dismissReportErrorBanner, openContextualErrorReport } from "./error-report";
import { openReleaseNotesModal } from "./updater-modal";
import { applyMcpAuthVisibility, openConfigTarget, openRawConfigModal, selectMcpTab } from "./raw-config";
import { closeModal, showCloneRepoModal, showConfirmModal, showManualPathModal, showModal, showNewWorktreeModal, showRenameSessionModal, showSwarmModal } from "./modals";
import { switchTerminalTab, toggleTerminal } from "./terminal";
import { handleStarterPrompt } from "./welcome";
import { openImporterModal } from "./importer-modal";
import { bindSessionInfoEvents, toggleSessionInfo } from "./session-info";
import { isLocale, t } from "../i18n";
import { cleanSessionTitle, displayWorkspacePath, escapeHtml, type Json } from "../lib/format";
import { THEME_OPTIONS, type ThemeId } from "../lib/themes";
import { bindGlobalKeymap } from "../shortcuts/keymap";
import { activeRepoCwd, applyUpdate, continueTurn, deleteSessionNote, exportSessionTranscript, fetchEnvironments, fetchGitBranches, fetchSystemInfo, fetchUpdateStatus, fetchWorkspaceRepos, loadExtensions, loadMemory, loadProvidersManage, loadSessionNotes, loadTelemetrySummary, loadVerticalPanels, loadVerticalSettings, loadVerticalStatusPills, newDraft, openWorkspace, patchSettings, pickWorkspace, refreshCatalog, refreshMcp, refreshSessionMcp, renameSession, resolveApproval, retryLastPrompt, revertEdit, runVerticalGuidedAction, runVerticalPanelAction, saveVerticalSettings, selectEnvironment, selectRepo, sendPrompt, startSwarm, stopTurn, switchGitBranch, switchLocale, switchModel, switchSession, updateDiagnostics } from "../state/actions";
import { copySystemInfo, systemInfoMarkdown, restartToUpdate } from "../state/actions-settings";
import { collapsedProjects, state, togglePinnedWorkspace } from "../state/store";
import { PERMISSION_MODES, REASONING_EFFORTS, SETTINGS_SECTIONS, type PermissionMode, type ReasoningEffort, type SettingsSection } from "../state/types";
import { $, applyTheme, renderArtifactsDrawer, renderChat, renderModeMenu, renderModelButton, renderSidePanel, renderUpdatePill, renderWorkspaceTabs, setInspector, toast } from "./shell-chrome";
import { buildGuidedFieldsPayload, buildSettingsValuesPayload, collectVerticalFormValues, inferVerticalActionFields, parsePackSettingsPayload } from "./vertical-panels";
import { bindComposerEvents } from "./shell-composer";
import { closeAllFloatingSurfaces, closeFloatingSurface, openFloatingSurface } from "../ui/floating";
import { mountSearchablePicker } from "../ui/picker";
import type { ShellView } from "../ui/app-shell";
function closeModeMenu(focusPill = false): void {
  const menu = document.querySelector<HTMLElement>("#mode-menu");
  if (menu) closeFloatingSurface(menu, false);
  document.querySelector("#permission-pill")?.setAttribute("aria-expanded", "false");
  if (focusPill) document.querySelector<HTMLElement>("#permission-pill")?.focus();
}
function openModeMenu(): void {
  renderModeMenu();
  const menu = $("#mode-menu");
  const anchor = $("#permission-pill");
  menu.hidden = false;
  anchor.setAttribute("aria-expanded", "true");
  openFloatingSurface({ anchor, surface: menu, placement: "bottom-end", margin: 8, onClose: () => { menu.hidden = true; anchor.setAttribute("aria-expanded", "false"); } });
  menu.querySelector<HTMLElement>(".mode-option.active")?.focus();
}
function applyPermissionMode(mode: PermissionMode): void {
  state.permissionMode = mode; localStorage.setItem("fcode-permission", mode);
  if (state.session) {
    void apiPost(`/api/v1/sessions/${state.session}/permission`, { mode }).catch((error) => toast(String(error)));
  }
  renderChat();
}
function cyclePermission(): void {
  const modes: PermissionMode[] = ["ask", "plan", "auto-edit", "swarm-auto"];
  applyPermissionMode(modes[(modes.indexOf(state.permissionMode) + 1) % modes.length]);
  toast(`permission · ${state.permissionMode}`);
}
function applyReasoning(effort: ReasoningEffort): void {
  state.reasoning = effort;
  localStorage.setItem("fcode-reasoning", state.reasoning);
  if (state.session) void switchModel(state.model);
  const pill = document.querySelector<HTMLElement>("#reasoning-pill");
  pill?.setAttribute("aria-expanded", "false");
  toast(`effort · ${state.reasoning}`);
  renderChat();
}
function cycleReasoning(): void {
  const efforts: ReasoningEffort[] = [...REASONING_EFFORTS];
  applyReasoning(efforts[(efforts.indexOf(state.reasoning) + 1) % efforts.length]!);
}
function closeReasoningMenu(focusPill = false): void {
  const menu = document.querySelector<HTMLElement>("#reasoning-menu");
  if (menu) closeFloatingSurface(menu, false);
  document.querySelector("#reasoning-pill")?.setAttribute("aria-expanded", "false");
  if (focusPill) document.querySelector<HTMLElement>("#reasoning-pill")?.focus();
}
function renderReasoningMenu(): void {
  const menu = document.querySelector<HTMLElement>("#reasoning-menu");
  if (!menu) return;
  menu.innerHTML = `<div class="popover-title">${escapeHtml(t("reasoning.title"))}</div>${REASONING_EFFORTS.map((effort) => {
    const active = state.reasoning === effort;
    return `<button type="button" class="mode-option reasoning-option ${active ? "active" : ""}" data-reasoning-option="${effort}" data-effort="${effort}" role="menuitemradio" aria-checked="${active}"><span class="mode-option-copy"><strong>${escapeHtml(t(`model.effort.${effort}`))}</strong><small>${escapeHtml(t(`reasoning.${effort}.desc`))}</small></span><span class="mode-option-mark" aria-hidden="true">${active ? "✓" : ""}</span></button>`;
  }).join("")}`;
}
function openReasoningMenu(): void {
  const menu = document.querySelector<HTMLElement>("#reasoning-menu");
  const anchor = document.querySelector<HTMLElement>("#reasoning-pill");
  if (!menu || !anchor) return;
  renderReasoningMenu();
  menu.hidden = false;
  anchor.setAttribute("aria-expanded", "true");
  openFloatingSurface({
    anchor,
    surface: menu,
    placement: "top-start",
    margin: 8,
    maxHeight: 320,
    onClose: () => {
      menu.hidden = true;
      anchor.setAttribute("aria-expanded", "false");
    },
  });
  menu.querySelector<HTMLElement>(".reasoning-option.active")?.focus();
}
function bindReasoningPicker(): void {
  const anchor = document.querySelector<HTMLElement>("#reasoning-pill");
  const menu = document.querySelector<HTMLElement>("#reasoning-menu");
  if (!anchor || !menu) return;
  anchor.addEventListener("click", () => {
    if (!menu.hidden) closeReasoningMenu(true);
    else openReasoningMenu();
  });
  anchor.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowDown" && event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    openReasoningMenu();
  });
  menu.addEventListener("click", (event) => {
    const option = (event.target as HTMLElement).closest<HTMLElement>("[data-reasoning-option]")?.dataset.reasoningOption;
    if (!option || !(REASONING_EFFORTS as readonly string[]).includes(option)) return;
    applyReasoning(option as ReasoningEffort);
    closeReasoningMenu(true);
  });
  menu.addEventListener("keydown", (event) => {
    const options = [...document.querySelectorAll<HTMLButtonElement>("#reasoning-menu [data-reasoning-option]")];
    if (options.length === 0) return;
    const index = options.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      options[event.key === "ArrowDown" ? (index + 1) % options.length : (index - 1 + options.length) % options.length]?.focus();
    } else if (event.key === "Enter") {
      event.preventDefault();
      (document.activeElement as HTMLElement | null)?.click();
    } else if (event.key === "Escape") {
      event.preventDefault();
      closeReasoningMenu(true);
    }
  });
}
function toggleSidebar(): void {
  const app = $("#app"); app.classList.toggle("sidebar-collapsed");
  $("#sidebar-toggle").setAttribute("aria-expanded", String(!app.classList.contains("sidebar-collapsed")));
}
function openDiff(): void { state.inspector = "diff"; renderInspectorView(startSwarm); setInspector(true); }
function bindModePicker(): void {
  $("#permission-pill").addEventListener("click", () => { if ($("#mode-menu").hidden) openModeMenu(); else closeModeMenu(); });
  $("#permission-pill").addEventListener("keydown", (event) => { if (event.key !== "ArrowDown" && event.key !== "Enter" && event.key !== " ") return; event.preventDefault(); openModeMenu(); });
  $("#mode-menu").addEventListener("click", (event) => {
    const rawMode = (event.target as HTMLElement).closest<HTMLElement>("[data-mode-option]")?.dataset.modeOption;
    if (!rawMode || !PERMISSION_MODES.includes(rawMode as PermissionMode)) return;
    const mode = rawMode as PermissionMode;
    applyPermissionMode(mode); closeModeMenu(true); toast(`permission · ${mode}`);
  });
  $("#mode-menu").addEventListener("keydown", (event) => {
    const options = [...document.querySelectorAll<HTMLButtonElement>("#mode-menu [data-mode-option]")];
    if (options.length === 0) return;
    const index = options.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === "ArrowDown" || event.key === "ArrowUp") { event.preventDefault(); options[event.key === "ArrowDown" ? (index + 1) % options.length : (index - 1 + options.length) % options.length]?.focus(); }
    else if (event.key === "Enter") { event.preventDefault(); (document.activeElement as HTMLElement | null)?.click(); }
    else if (event.key === "Escape") { event.preventDefault(); closeModeMenu(true); }
  });
}
function closeRepoMenu(anchor?: HTMLElement | null): void {
  const menu = document.querySelector<HTMLElement>("#repo-menu");
  if (menu) {
    menu.hidden = true;
    closeFloatingSurface(menu, false);
  }
  closeAllFloatingSurfaces();
  anchor?.focus();
}

function openCreateBranchDialog(cwd: string, dirty: boolean): void {
  showModal(`<h2>${escapeHtml(t("repos.createBranch"))}</h2>
    <p>${escapeHtml(t("repos.branchPickerHint"))}</p>
    <form id="create-branch-form">
      <label for="new-branch-name">${escapeHtml(t("repos.createBranchPrompt"))}</label>
      <input id="new-branch-name" name="branch" type="text" placeholder="feat/my-change" autocomplete="off" spellcheck="false" />
      <p class="form-error" id="create-branch-error" role="alert"></p>
      <div class="modal-actions">
        <button type="button" class="ghost-button" data-close-modal="1">${escapeHtml(t("common.cancel"))}</button>
        <button type="submit" class="primary-button">${escapeHtml(t("repos.createBranchAction"))}</button>
      </div>
    </form>`);
  const form = document.querySelector<HTMLFormElement>("#create-branch-form");
  if (!form) return;
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const input = form.querySelector<HTMLInputElement>("#new-branch-name");
    const errorEl = form.querySelector<HTMLElement>("#create-branch-error");
    const name = input?.value.trim() ?? "";
    if (!name || name.startsWith("-") || /[\s\\~^:?*[\]@]|\.\.|\/\/|^\/|\/$/.test(name)) {
      if (errorEl) errorEl.textContent = t("repos.switchFailed", { error: name || "empty" });
      input?.focus();
      return;
    }
    closeModal();
    const run = async () => {
      const result = await switchGitBranch(name, { create: true, cwd });
      if (result) await fetchWorkspaceRepos(state.cwd);
    };
    if (dirty) {
      showConfirmModal({
        title: t("repos.dirtyWarningTitle"),
        message: t("repos.dirtyWarningMessage"),
        confirmLabel: t("repos.createBranchAction"),
        onConfirm: run,
      });
    } else {
      void run();
    }
  });
}

async function openRepoPicker(anchor: HTMLElement, placement: "bottom-start" | "top-start"): Promise<void> {
  const menu = document.querySelector<HTMLElement>("#repo-menu");
  if (!menu) return;
  if (!menu.hidden) {
    closeRepoMenu(anchor);
    return;
  }
  const repos = state.discoveredRepos;
  if (repos.length === 0) {
    toast(t("repos.noBranches"));
    return;
  }
  const multi = repos.length > 1;
  const selected = repos.find((repo) => String(repo.path) === state.selectedRepoPath) ?? repos.find((repo) => repo.is_root) ?? repos[0]!;
  const repoPath = multi ? String(selected.path) : activeRepoCwd();
  menu.hidden = false;
  menu.innerHTML = `<div class="picker-empty" role="status">${escapeHtml(t("repos.loading"))}</div>`;
  openFloatingSurface({
    anchor,
    surface: menu,
    placement,
    margin: 8,
    maxHeight: 380,
    onClose: () => { menu.hidden = true; },
  });
  const branches = await fetchGitBranches(repoPath);
  if (menu.hidden) return;
  const items: Array<{
    id: string;
    label: string;
    subtitle?: string;
    badge?: string;
    badgeTone?: "ready" | "dirty" | "clean" | "neutral";
    section?: string;
    active?: boolean;
    meta?: Record<string, string>;
  }> = [];
  if (multi) {
    for (const repo of repos) {
      items.push({
        id: `repo:${repo.path}`,
        label: repo.name,
        subtitle: displayWorkspacePath(repo.relative_path || repo.path),
        badge: repo.branch || state.branch || "main",
        badgeTone: repo.dirty ? "dirty" : "clean",
        section: t("repos.repositories"),
        active: String(repo.path) === String(selected.path),
        meta: { kind: "repo", path: String(repo.path) },
      });
    }
  }
  if (branches) {
    const branchSection = multi ? `${t("repos.branches")} · ${selected.name}` : t("repos.branches");
    for (const branch of branches.branches.filter((entry) => !entry.remote || entry.current)) {
      items.push({
        id: `branch:${branch.name}`,
        label: branch.name,
        subtitle: branch.remote ? t("repos.remoteBranch") : (branch.current ? t("repos.currentBranch") : undefined),
        badge: branch.current ? t("repos.currentBranch") : undefined,
        badgeTone: branch.current ? "ready" : "neutral",
        section: branchSection,
        active: branch.current,
        meta: {
          kind: "branch",
          cwd: repoPath,
          branch: branch.name,
          current: branch.current ? "1" : "0",
          dirty: branches.dirty ? "1" : "0",
        },
      });
    }
  }
  items.push({
    id: "__new_branch__",
    label: t("repos.createBranch"),
    subtitle: t("repos.branchPickerHint"),
    badge: "+",
    badgeTone: "neutral",
    section: multi ? `${t("repos.branches")} · ${selected.name}` : t("repos.branches"),
    meta: { kind: "new_branch", cwd: repoPath, dirty: branches?.dirty ? "1" : "0" },
  });
  mountSearchablePicker(menu, {
    title: multi ? t("repos.repositoriesAndBranches") : t("repos.switchBranch"),
    searchPlaceholder: multi ? t("repos.searchRepos") : t("repos.searchBranches"),
    emptyText: t("repos.noBranches"),
    items,
    onSelect: (item) => {
      const kind = item.meta?.kind ?? "";
      if (kind === "repo") {
        const path = item.meta?.path ?? item.id.replace(/^repo:/, "");
        selectRepo(path);
        closeAllFloatingSurfaces();
        menu.hidden = true;
        renderChat();
        void openRepoPicker(anchor, placement);
        return;
      }
      const cwd = item.meta?.cwd ?? repoPath;
      const dirty = item.meta?.dirty === "1";
      closeRepoMenu(anchor);
      if (kind === "new_branch") {
        openCreateBranchDialog(cwd, dirty);
        return;
      }
      const branch = item.meta?.branch ?? item.id.replace(/^branch:/, "");
      if (!branch || item.meta?.current === "1") return;
      const run = async () => {
        const result = await switchGitBranch(branch, { cwd });
        if (result) await fetchWorkspaceRepos(state.cwd);
      };
      if (dirty) {
        showConfirmModal({
          title: t("repos.dirtyWarningTitle"),
          message: t("repos.dirtyWarningMessage"),
          confirmLabel: t("repos.switchBranch"),
          onConfirm: run,
        });
      } else {
        void run();
      }
    },
    onEscape: () => closeRepoMenu(anchor),
  });
  menu.querySelector<HTMLInputElement>("[data-picker-search]")?.focus();
}

function bindRepoPicker(): void {
  const toggle = (anchor: HTMLElement, placement: "bottom-start" | "top-start") => {
    void openRepoPicker(anchor, placement);
  };
  document.querySelector("#branch")?.addEventListener("click", (e) => toggle(e.currentTarget as HTMLElement, "bottom-start"));
  document.querySelector("#deck-branch")?.addEventListener("click", (e) => toggle(e.currentTarget as HTMLElement, "top-start"));
}
function bindEnvPicker(): void {
  const sidebarAnchor = document.querySelector<HTMLElement>("#environment-pill-sidebar");
  const composerAnchor = $("#environment-pill");
  const anchors = [composerAnchor, sidebarAnchor].filter(
    (node): node is HTMLElement => Boolean(node),
  );
  const menu = $("#env-menu");
  const show = (anchor: HTMLElement) => {
    const envs = [...state.discoveredEnvironments];
    if (!envs.some((env) => env.id === "local" || env.kind === "local")) {
      envs.unshift({ id: "local", name: t("env.local"), kind: "local", source: "local" });
    }
    mountSearchablePicker(menu, {
      title: t("env.pickerTitle"),
      searchPlaceholder: "Search environments…",
      items: envs.map((env) => {
        const detail = env.kind === "wsl" ? (env.distro || t("env.wsl")) : env.kind === "ssh" ? ([env.user, env.host].filter(Boolean).join("@") || t("env.ssh")) : t("env.local");
        return { id: env.id, label: env.name, subtitle: detail, badge: env.kind, badgeTone: env.kind === "local" ? "ready" : "neutral", active: env.id === state.activeEnvironmentId };
      }),
      onSelect: (item) => { void selectEnvironment(item.id); menu.hidden = true; closeAllFloatingSurfaces(); },
      onEscape: () => { menu.hidden = true; closeAllFloatingSurfaces(); anchor.focus(); },
    });
    menu.hidden = false;
    for (const node of anchors) node.setAttribute("aria-expanded", "true");
    openFloatingSurface({
      anchor,
      surface: menu,
      placement: "top-start",
      margin: 8,
      onClose: () => {
        menu.hidden = true;
        for (const node of anchors) node.setAttribute("aria-expanded", "false");
      },
    });
    menu.querySelector<HTMLInputElement>("[data-picker-search]")?.focus();
  };
  for (const anchor of anchors) {
    anchor.setAttribute("aria-haspopup", "true");
    anchor.setAttribute("aria-expanded", "false");
    anchor.addEventListener("click", () => {
      if (!menu.hidden) {
        closeFloatingSurface(menu, false);
        return;
      }
      if (state.discoveredEnvironments.length === 0) {
        void fetchEnvironments().then(() => show(anchor));
      } else {
        show(anchor);
      }
    });
  }
}
export function openRenameSessionDialog(sessionId?: string): void {
  const target = (sessionId ?? state.session ?? "").trim();
  if (!target) {
    toast(t("session.renameNoSession"));
    return;
  }
  const row = state.sessions.find((item) => item.id === target);
  const initial = target === state.session ? state.title : (row?.title ?? state.title);
  showRenameSessionModal({
    initialTitle: cleanSessionTitle(initial),
    onRename: (title) => renameSession(title, target),
  });
}

function bindSidebarTabs(showShellView: (view: ShellView) => void): void {
  $("#side-tabs").addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    if (target.closest("[data-action='search']")) { openCommandPalette(); return; }
    const button = target.closest<HTMLButtonElement>("[data-tab]");
    if (!button) return;
    const tab = button.dataset.tab ?? "sessions";
    state.sideTab = tab;
    if (tab === "sessions") showShellView("chat");
    else if (tab === "schedules") showShellView("automations");
    else if (tab === "mcp") showShellView("mcp");
    else if (tab === "plugins") showShellView("plugins");
    else if (tab === "models") showShellView("models");
    else if (tab === "memory") showShellView("memory");
    else if (tab === "settings") { state.settingsSection = "general"; showShellView("settings"); }
    renderSidePanel();
  });
  $("#side-panel").addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const actionButton = target.closest<HTMLElement>("[data-action]");
    const action = actionButton?.dataset.action, id = actionButton?.dataset.id ?? "";
    if (action === "session") void switchSession(id).catch((error) => toast(String(error)));
  });
}
function bindModelPicker(): void {
  const button = $("#model-button");
  const menu = $("#model-menu");
  const list = $("#model-list");
  const search = $<HTMLInputElement>("#model-search");
  const modelItems = () => [...list.querySelectorAll<HTMLButtonElement>("[data-model]")];

  button.addEventListener("click", () => {
    if (!menu.hidden) { closeFloatingSurface(menu, false); button.setAttribute("aria-expanded", "false"); return; }
    list.innerHTML = renderModelMenuMarkup(state);
    search.value = "";
    button.setAttribute("aria-expanded", "true");
    openFloatingSurface({ anchor: button, surface: menu, placement: "top-start", margin: 8, maxHeight: 360, onClose: () => { menu.hidden = true; button.setAttribute("aria-expanded", "false"); } });
    search.focus();
  });
  search.addEventListener("input", () => { list.innerHTML = renderModelMenuMarkup(state, search.value); });
  menu.addEventListener("keydown", (event) => {
    const options = modelItems();
    if (event.key === "Escape") {
      event.preventDefault();
      closeFloatingSurface(menu, true);
      button.setAttribute("aria-expanded", "false");
      return;
    }
    if (options.length === 0) return;
    const active = document.activeElement as HTMLElement | null;
    const idx = active ? options.indexOf(active as HTMLButtonElement) : -1;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      const next = idx < 0 ? 0 : (idx + 1) % options.length;
      options[next]?.focus();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      if (idx <= 0) search.focus();
      else options[idx - 1]?.focus();
    } else if (event.key === "Home" && active !== search) {
      event.preventDefault();
      options[0]?.focus();
    } else if (event.key === "End" && active !== search) {
      event.preventDefault();
      options[options.length - 1]?.focus();
    } else if (event.key === "Enter" && active === search) {
      const first = options[0];
      if (first) {
        event.preventDefault();
        first.click();
      }
    }
  });
  list.addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const orchestrator = target.closest<HTMLElement>("[data-orchestrator-mode]")?.dataset.orchestratorMode;
    if (orchestrator === "auto" || orchestrator === "manual") {
      state.orchestratorMode = orchestrator;
      localStorage.setItem("fcode-orchestrator", orchestrator);
      void patchSettings({ swarm_auto_routing: orchestrator === "auto" });
      list.innerHTML = renderModelMenuMarkup(state, search.value);
      renderModelButton(); return;
    }
    const model = target.closest<HTMLElement>("[data-model]")?.dataset.model;
    if (model) { closeFloatingSurface(menu, false); closeAllFloatingSurfaces(); void switchModel(model); }
  });
}
function bindWorkspaceChrome(showShellView: (view: ShellView) => void): void {
  $("#new-session").addEventListener("click", () => { showShellView("chat"); newDraft(); });
  $("#workspace-open").addEventListener("click", () => void pickWorkspace());
  $("#tree-open").addEventListener("click", () => void pickWorkspace());
  $("#deck-workspace").addEventListener("click", () => void pickWorkspace());
  const wsButton = $("#workspace-menu-button");
  const wsMenu = $("#workspace-menu");
  const openWs = () => {
    mountSearchablePicker(wsMenu, {
      title: t("workspace.switcher.title"),
      searchPlaceholder: t("workspace.switcher.search") || "Search workspaces…",
      items: state.workspaces.map((e) => ({
        id: e.path,
        label: `${e.pinned ? "★ " : ""}${e.name}`,
        subtitle: displayWorkspacePath(e.path),
        active: e.path === state.cwd,
        badge: e.pinned ? "pinned" : undefined,
      })),
      headerHtml: `<div class="picker-quick-actions">
        <button type="button" class="ghost-button small" data-action="new-window">${t("chrome.newWindow")}</button>
        <button type="button" class="ghost-button small" data-action="clone-repo">${t("chrome.cloneRepo")}</button>
        <button type="button" class="ghost-button small" data-action="new-worktree">${t("chrome.newWorktree")}</button>
        <button type="button" class="ghost-button small" data-action="manual-path">${t("chrome.enterPath")}</button>
        <button type="button" class="ghost-button small" data-action="pick-folder">${t("chrome.openFolderMenu")}</button>
      </div>`,
      onSelect: (item) => { wsMenu.hidden = true; closeAllFloatingSurfaces(); void openWorkspace(item.id); },
      onEscape: () => { wsMenu.hidden = true; closeAllFloatingSurfaces(); wsButton.focus(); },
    });
    wsMenu.hidden = false;
    wsButton.setAttribute("aria-expanded", "true");
    openFloatingSurface({ anchor: wsButton, surface: wsMenu, placement: "bottom-start", margin: 8, maxHeight: 360, onClose: () => { wsMenu.hidden = true; wsButton.setAttribute("aria-expanded", "false"); } });
    wsMenu.querySelector<HTMLInputElement>("[data-picker-search]")?.focus();
  };
  wsButton.addEventListener("click", () => { if (wsMenu.hidden) openWs(); else closeFloatingSurface(wsMenu, false); });
  wsMenu.addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const pin = target.closest<HTMLElement>("[data-pin]")?.dataset.pin;
    if (pin) { togglePinnedWorkspace(pin); renderWorkspaceTabs(); openWs(); return; }
    const action = target.closest<HTMLElement>("[data-action]")?.dataset.action;
    if (action === "new-window") { wsMenu.hidden = true; closeAllFloatingSurfaces(); void openNewWindow(state.cwd || null, state.session); }
    else if (action === "pick-folder") { wsMenu.hidden = true; closeAllFloatingSurfaces(); void pickWorkspace(); }
    else if (action === "manual-path") { wsMenu.hidden = true; closeAllFloatingSurfaces(); showManualPathModal(openWorkspace); }
    else if (action === "clone-repo") { wsMenu.hidden = true; closeAllFloatingSurfaces(); showCloneRepoModal(openWorkspace, toast); }
    else if (action === "new-worktree") { wsMenu.hidden = true; closeAllFloatingSurfaces(); showNewWorktreeModal(openWorkspace, toast); }
  });
  $("#workspace-tabs").addEventListener("click", (event) => {
    const path = (event.target as HTMLElement).closest<HTMLElement>("[data-workspace]")?.dataset.workspace;
    if (path) void openWorkspace(path);
  });
  $("#session-title").addEventListener("click", () => openRenameSessionDialog());
  $("#session-title").addEventListener("keydown", (event) => {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    openRenameSessionDialog();
  });
  $("#project-tree").addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const renameId = target.closest<HTMLElement>("[data-session-rename]")?.dataset.sessionRename;
    if (renameId) {
      event.stopPropagation();
      openRenameSessionDialog(renameId);
      return;
    }
    const sessionMenuId = target.closest<HTMLElement>("[data-session-menu]")?.dataset.sessionMenu;
    if (sessionMenuId) {
      event.stopPropagation();
      openSessionContextMenu(sessionMenuId, target.closest<HTMLElement>("[data-session-menu]"));
      return;
    }
    const projectNew = target.closest<HTMLElement>("[data-project-new-session]")?.dataset.projectNewSession;
    if (projectNew) {
      event.stopPropagation();
      if (projectNew !== state.cwd) {
        void openWorkspace(projectNew).then(() => { showShellView("chat"); newDraft(); });
      } else {
        showShellView("chat");
        newDraft();
      }
      return;
    }
    const projectMenuPath = target.closest<HTMLElement>("[data-project-menu]")?.dataset.projectMenu;
    if (projectMenuPath) {
      event.stopPropagation();
      openProjectContextMenu(projectMenuPath, target.closest<HTMLElement>("[data-project-menu]"));
      return;
    }
    const session = target.closest<HTMLElement>("[data-tree-session]")?.dataset.treeSession;
    if (session) { void switchSession(session).catch((error) => toast(String(error))); setInspector(false); return; }
    const project = target.closest<HTMLElement>("[data-tree-project]")?.dataset.treeProject;
    if (!project) return;
    if (project !== state.cwd) { void openWorkspace(project); return; }
    showShellView("chat");
    if (collapsedProjects.has(project)) collapsedProjects.delete(project); else collapsedProjects.add(project);
    renderChat();
  });
}
function bindChatChrome(showShellView: (view: ShellView) => void): void {
  $("#chat").addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const example = target.closest<HTMLElement>("[data-example]")?.dataset.example;
    if (example) { void handleStarterPrompt(example, state, { onSend: sendPrompt, onOpenProviderWizard: () => { void loadProvidersManage().then(() => openWizardDialog()); }, onNotify: toast }); return; }
    const action = target.closest<HTMLElement>("[data-action]")?.dataset.action;
    if (action === "continue-turn") { void continueTurn(); return; }
    if (action === "retry-last-prompt") { void retryLastPrompt(); return; }
    if (action === "custom-provider") void loadProvidersManage().then(() => openWizardDialog());
    else if (action === "open-automations-studio") showShellView("automations");
    else if (action === "open-settings-hub") showShellView("settings");
    else if (action === "open-swarm-inspector") { state.inspector = "swarm"; renderInspectorView(startSwarm); setInspector(true); }
  });
  bindChatInteractions($("#chat"), {
    onOpenArtifact: (kind, code) => {
      try { extractArtifactsFromMarkdown(`\`\`\`${kind}\n${code}\n\`\`\``); } catch { /* keep preview resilient */ }
      state.artifactsOpen = true; renderArtifactsDrawer();
    },
  });
  $("#artifacts-pill").addEventListener("click", () => { state.artifactsOpen = true; renderArtifactsDrawer(); });
}
const verticalFormsInFlight = new WeakSet<HTMLFormElement>();

async function submitVerticalForm(form: HTMLFormElement): Promise<boolean> {
  if (verticalFormsInFlight.has(form)) return true;
  verticalFormsInFlight.add(form);
  const submit = typeof form.querySelector === "function"
    ? form.querySelector<HTMLButtonElement>('button[type="submit"]')
    : null;
  const wasDisabled = submit?.disabled ?? false;
  if (submit) submit.disabled = true;
  try {
    const settingsForm = form.closest<HTMLFormElement>("[data-vertical-settings-form]");
    if (settingsForm) {
      try {
        const settings = parsePackSettingsPayload({ settings: state.verticalSettings });
        const raw = collectVerticalFormValues(settingsForm, "data-vertical-setting");
        const built = buildSettingsValuesPayload(settings, raw);
        if (!built.ok) {
          toast(t("vertical.settingsInvalid", { error: built.error ?? "invalid settings" }));
          return true;
        }
        await saveVerticalSettings(built.values ?? {});
      } catch (error) {
        toast(t("vertical.settingsInvalid", { error: String((error as Error)?.message ?? error) }));
      }
      return true;
    }
    const actionForm = form.closest<HTMLFormElement>("[data-vertical-action-form]");
    if (actionForm) {
      try {
        const actionId = actionForm.dataset.verticalAction ?? "";
        const command = actionForm.dataset.verticalCommand ?? "";
        const panelId = actionForm.dataset.verticalPanel ?? "";
        if (!actionId || !command) return true;
        const fields = inferVerticalActionFields(actionForm);
        const raw = collectVerticalFormValues(actionForm, "data-vertical-field");
        const built = buildGuidedFieldsPayload(fields, raw);
        if (!built.ok) {
          toast(t("vertical.invalidActionFields", { error: built.error ?? "invalid fields" }));
          return true;
        }
        await runVerticalGuidedAction({
          panelId,
          actionId,
          command,
          fields: built.values ?? {},
        });
      } catch (error) {
        toast(t("vertical.panelActionFailed", { error: String((error as Error)?.message ?? error) }));
      }
      return true;
    }
    return false;
  } finally {
    if (submit) submit.disabled = wasDisabled;
    verticalFormsInFlight.delete(form);
  }
}

function verticalActionButton(target: HTMLElement | null): HTMLElement | null {
  const button = target?.closest<HTMLElement>("button[data-vertical-command]");
  if (!button || button.closest("[data-vertical-action-form]")) return null;
  return button;
}

export function bindVerticalContainer(node: HTMLElement | null): void {
  if (!node) return;
  node.addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const refresh = target.closest<HTMLElement>("[data-vertical-refresh]");
    if (refresh) {
      void Promise.all([loadVerticalPanels(), loadVerticalStatusPills()]);
      return;
    }
    const actionEl = verticalActionButton(target);
    if (actionEl) {
      const command = actionEl.dataset.verticalCommand ?? "";
      let args: string[] = [];
      try {
        const parsed = JSON.parse(actionEl.dataset.verticalArgs ?? "[]");
        if (Array.isArray(parsed)) args = parsed.map(String);
      } catch {
        args = [];
      }
      void runVerticalPanelAction(command, args);
    }
  });
  node.addEventListener("submit", async (event) => {
    const form = event.target as HTMLFormElement;
    if (!form?.matches?.("[data-vertical-settings-form], [data-vertical-action-form]")) return;
    event.preventDefault();
    try {
      await submitVerticalForm(form);
    } catch (error) {
      toast(String(error));
    }
  });
}

function bindInspectorChrome(): void {
  $("#approval-slot").addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const decision = target.closest<HTMLElement>("[data-approval]")?.dataset.approval as ApprovalDecision | undefined;
    if (decision) void resolveApproval(decision);
    else if (target.closest("[data-approval-inspect]")) { state.approvalInspect = !state.approvalInspect; renderChat(); }
  });
  $("#inspector-toggle").addEventListener("click", () => setInspector(!$("#app").classList.contains("inspector-open")));
  $("#inspector-close").addEventListener("click", () => setInspector(false));
  $("#inspector-scrim").addEventListener("click", () => setInspector(false));
  $("#inspector-tabs").addEventListener("click", (event) => {
    const panel = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-panel]")?.dataset.panel;
    if (!panel) return;
    state.inspector = panel;
    if (panel === "memory") void loadMemory();
    if (panel === "notes") void loadSessionNotes();
    if (panel === "vertical") {
      void Promise.all([loadVerticalPanels(), loadVerticalStatusPills(), loadVerticalSettings()]);
    }
    if (panel === "snapshot") void refreshSessionMcp();
    renderInspectorView(startSwarm); setInspector(true);
  });
  $("#inspector-tabs").addEventListener("keydown", (event) => {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const tabs = [...document.querySelectorAll<HTMLButtonElement>("#inspector-tabs [data-panel]")];
    if (tabs.length === 0) return;
    const current = tabs.findIndex((tab) => tab.dataset.panel === state.inspector);
    let nextIndex = 0;
    if (event.key === "Home") nextIndex = 0;
    else if (event.key === "End") nextIndex = tabs.length - 1;
    else if (event.key === "ArrowRight") nextIndex = (current + 1) % tabs.length;
    else nextIndex = (current - 1 + tabs.length) % tabs.length;
    tabs[nextIndex]?.click();
    tabs[nextIndex]?.focus();
  });  $("#inspector-body").addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const mode = target.closest<HTMLElement>("[data-diff-mode]")?.dataset.diffMode;
    if (mode) { state.diffMode = mode as "unified" | "split"; renderInspectorView(startSwarm); return; }
    if (target.closest("[data-diff-copy]")) { void navigator.clipboard.writeText(state.diff.map((line) => `${line.marker} ${line.text}`).join("\n")); toast(t("toast.copied")); return; }
    if (target.closest("[data-diff-revert]")) { void revertEdit(); return; }
    const noteDelete = target.closest<HTMLElement>("[data-note-delete]")?.dataset.noteDelete;
    if (noteDelete) { void deleteSessionNote(noteDelete); return; }
    if (target.closest("[data-note-export]")) { void exportSessionTranscript(); return; }
    if (target.closest("[data-notes-retry]")) { void loadSessionNotes(); return; }
    const verticalRefresh = target.closest<HTMLElement>("[data-vertical-refresh]")?.dataset.verticalRefresh;
    if (verticalRefresh !== undefined && target.closest("[data-vertical-refresh]")) {
      void Promise.all([loadVerticalPanels(), loadVerticalStatusPills()]);
      return;
    }
    const actionEl = verticalActionButton(target);
    if (actionEl) {
      const command = actionEl.dataset.verticalCommand ?? "";
      let args: string[] = [];
      try {
        const parsed = JSON.parse(actionEl.dataset.verticalArgs ?? "[]");
        if (Array.isArray(parsed)) args = parsed.map(String);
      } catch {
        args = [];
      }
      void runVerticalPanelAction(command, args);
      return;
    }
    if (target.closest("[data-action='start-swarm']")) showSwarmModal(startSwarm);
  });
  for (const container of ["#vertical-workbench", "#vertical-sidebar", "#vertical-topbar-panels"]) {
    bindVerticalContainer(document.querySelector<HTMLElement>(container));
  }
  $("#inspector-body").addEventListener("input", (event) => {
    const input = event.target as HTMLInputElement;
    if (input.id !== "diff-filter") return;
    state.diffFilter = input.value; renderInspectorView(startSwarm); document.querySelector<HTMLInputElement>("#diff-filter")?.focus();
  });
  $("#inspector-body").addEventListener("submit", async (event) => {
    const form = event.target as HTMLFormElement;
    event.preventDefault();
    try {
      if (await submitVerticalForm(form)) return;
      await handleSharedFormSubmit(form, {
        toast,
        onAfterChange: () => renderInspectorView(startSwarm),
      });
    } catch (error) {
      toast(String(error));
    }
  });
}
function bindUtilityChrome(showShellView: (view: ShellView) => void): void {
  document.addEventListener("click", (event) => {
    const target = event.target as HTMLElement | null;
    const link = target?.closest?.<HTMLAnchorElement>("a[data-external-link], a[href^='http']");
    if (link && (link.target === "_blank" || link.hasAttribute("data-external-link"))) {
      event.preventDefault();
      void openExternalUrl(link.href || link.getAttribute("href") || "");
    }
  });
  const updatePill = document.querySelector<HTMLButtonElement>("#update-pill");
  updatePill?.addEventListener("click", async () => {
    if (state.updateProgress?.phase === "ready_to_restart" || state.updateReady) {
      await restartToUpdate();
      renderUpdatePill();
      return;
    }
    if (state.updateProgress?.phase === "downloading") {
      const settingsTab = document.querySelector<HTMLElement>("#side-tabs [data-tab='settings']");
      settingsTab?.click();
      return;
    }
    await applyUpdate();
    renderUpdatePill();
  });
  document.addEventListener("click", async (event) => {
    const target = event.target as HTMLElement | null;
    const reportButton = target?.closest?.<HTMLElement>("[data-action='report-error']");
    if (reportButton) {
      event.preventDefault();
      await openContextualErrorReport({
        code: reportButton.dataset.errorCode,
        message: reportButton.dataset.errorMessage,
        details: reportButton.dataset.errorDetails,
      });
      return;
    }
    if (target?.closest?.("[data-action='dismiss-report-error']")) {
      event.preventDefault();
      dismissReportErrorBanner();
      return;
    }
  });
  $("#sidebar-toggle").addEventListener("click", toggleSidebar);
  bindReasoningPicker();
  $("#theme-toggle").addEventListener("click", () => {
    state.theme = state.theme === "dark" ? "light" : state.theme === "light" ? "system" : "dark";
    applyTheme(); void patchSettings({ theme: state.theme }); toast(`theme · ${state.theme}`);
  });
  $("#modal").addEventListener("click", (event) => { if (event.target === $("#modal")) closeModal(); });
  $("#command-input").addEventListener("input", renderCommandPalette);
  $("#command-input").addEventListener("keydown", (event) => {
    if (event.key === "Enter") { event.preventDefault(); void runPaletteSelection(); }
    if (event.key === "ArrowDown") { state.commandSelection += 1; renderCommandPalette(); }
    if (event.key === "ArrowUp") { state.commandSelection = Math.max(0, state.commandSelection - 1); renderCommandPalette(); }
  });
  $("#command-list").addEventListener("click", (event) => { const index = (event.target as HTMLElement).closest<HTMLElement>("[data-command-index]")?.dataset.commandIndex; if (index !== undefined) { state.commandSelection = Number(index); void runPaletteSelection(); } });
  $("#command-palette").addEventListener("click", (event) => { if (event.target === $("#command-palette")) closeCommandPalette(); });
  $("#terminal-button").addEventListener("click", () => void toggleTerminal(undefined, toast));
  $("#terminal-close").addEventListener("click", () => void toggleTerminal(false, toast));
  $("#terminal-drawer").addEventListener("click", (event) => { const tab = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-terminal]")?.dataset.terminal as "pty" | "log" | undefined; if (tab) switchTerminalTab(tab); });
  $("#terminal-drawer").addEventListener("keydown", (event) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const tabs = [...document.querySelectorAll<HTMLButtonElement>("#terminal-drawer [data-terminal]")];
    const next = tabs[(tabs.findIndex((tab) => tab.dataset.terminal === state.terminalTab) + (event.key === "ArrowRight" ? 1 : tabs.length - 1)) % tabs.length];
    next?.click(); next?.focus();
  });

  // Main view interactive controls (MCP/Plugins/Models/Settings pages)
  const mainViews = $("#main-views");
  const rerenderActive = () => {
    const v = (state.activeView as ShellView) || "chat";
    if (v !== "chat") (window as unknown as { __fcodeRenderShellView?: () => void }).__fcodeRenderShellView?.();
  };
  const rerenderActivePreservingInput = (activeEl: HTMLInputElement | HTMLTextAreaElement | null) => {
    const selStart = activeEl?.selectionStart ?? null;
    const selEnd = activeEl?.selectionEnd ?? null;
    const id = activeEl?.id || "";
    const name = (activeEl as HTMLInputElement | null)?.name || "";
    const datasetKey = (activeEl as HTMLElement | null)?.dataset?.modelsSearch !== undefined ? "data-models-search" : (activeEl as HTMLElement | null)?.dataset?.providerCatalogSearch !== undefined ? "data-provider-catalog-search" : "";
    rerenderActive();
    let next: HTMLInputElement | HTMLTextAreaElement | null = null;
    if (id) next = document.querySelector<HTMLInputElement | HTMLTextAreaElement>(`#${CSS.escape(id)}`);
    if (!next && datasetKey) next = document.querySelector<HTMLInputElement | HTMLTextAreaElement>(`[${datasetKey}]`);
    if (!next && name) next = document.querySelector<HTMLInputElement | HTMLTextAreaElement>(`[name="${CSS.escape(name)}"]`);
    if (next) {
      next.focus({ preventScroll: true });
      if (selStart !== null && selEnd !== null) {
        try { next.setSelectionRange(selStart, selEnd); } catch { /* ignore */ }
      }
    }
  };

  mainViews.addEventListener("click", async (event) => {
    try {
    const target = event.target as HTMLElement;
    const mcpTab = target.closest<HTMLElement>("[data-mcp-tab]")?.dataset.mcpTab;
    if (mcpTab) {
      selectMcpTab(target.closest<HTMLFormElement>("form"), mcpTab);
      return;
    }
    const pluginsTab = target.closest<HTMLElement>("[data-plugins-tab]")?.dataset.pluginsTab;
    if (pluginsTab === "plugins" || pluginsTab === "skills") {
      state.pluginsTab = pluginsTab;
      rerenderActive();
      return;
    }
    const skillToggle = target.closest<HTMLElement>("[data-skill-toggle]");
    if (skillToggle) {
      const name = skillToggle.dataset.skillName ?? "";
      if (name) {
        await apiPost(`/api/v1/skills/${encodeURIComponent(name)}/toggle`, {
          enabled: skillToggle.dataset.enabled !== "1",
          cwd: state.cwd,
        });
        await loadExtensions();
        toast(t("skills.toggled"));
        rerenderActive();
      }
      return;
    }
    const actionEl = target.closest<HTMLElement>("[data-action]");
    const action = actionEl?.dataset.action;

    // Handle MCP toggle/remove even when no data-action wrapper is used.
    if (action === "mcp-toggle" || (!action && target.closest<HTMLElement>("[data-mcp-toggle]"))) {
      const mcpToggle = target.closest<HTMLElement>("[data-mcp-toggle], [data-action='mcp-toggle']");
      const id = mcpToggle?.dataset.id ?? mcpToggle?.dataset.mcpToggle;
      if (id) { await apiPost(`/api/v1/mcp/${encodeURIComponent(id)}/toggle`, {}); await refreshMcp(); rerenderActive(); }
      return;
    }
    if (action === "mcp-remove" || (!action && target.closest<HTMLElement>("[data-mcp-remove]"))) {
      const mcpRemove = target.closest<HTMLElement>("[data-action='mcp-remove'], [data-mcp-remove]");
      const mcpId = (mcpRemove?.dataset.id ?? target.closest<HTMLElement>("[data-id]")?.dataset.id);
      if (mcpId) {
        showConfirmModal({
          title: t("common.delete"),
          message: `Remove MCP server "${mcpId}"?`,
          confirmLabel: t("common.delete"),
          onError: (err) => toast(String(err)),
          onConfirm: async () => {
            await apiDelete(`/api/v1/mcp/${encodeURIComponent(mcpId)}`);
            await refreshMcp();
            rerenderActive();
          },
        });
      }
      return;
    }

    // Plugin actions (work from cards inside #main-views)
    const pluginAction = target.closest<HTMLElement>("[data-plugin-toggle], [data-plugin-reload], [data-plugin-execute], [data-plugin-delete]");
    if (pluginAction) {
      const name = pluginAction.dataset.pluginName ?? "";
      if (name) {
        if (pluginAction.hasAttribute("data-plugin-toggle")) {
          const enable = pluginAction.dataset.enabled !== "1";
          await apiPost(`/api/v1/plugins/${encodeURIComponent(name)}/${enable ? "enable" : "disable"}`, {});
        } else if (pluginAction.hasAttribute("data-plugin-reload")) {
          await apiPost(`/api/v1/plugins/${encodeURIComponent(name)}/reload`, {});
        } else if (pluginAction.hasAttribute("data-plugin-execute")) {
          const plugins = state.pluginsRuntime?.snapshot?.plugins as Json[] | undefined;
          const pluginRow = plugins?.find((p) => p.name === name);
          const cmds = Array.isArray(pluginRow?.commands) ? pluginRow.commands : [];
          const cmd = cmds[0] ? String(cmds[0]) : name;
          const res = await apiPost<Json>(`/api/v1/plugins/${encodeURIComponent(name)}/execute`, { command: cmd, cwd: state.cwd, args: [] });
          toast(String(res.output ?? `Executed ${name}`));
        } else if (pluginAction.hasAttribute("data-plugin-delete")) {
          showConfirmModal({
            title: t("common.delete"),
            message: `Delete plugin "${name}"?`,
            confirmLabel: t("common.delete"),
            onError: (err) => toast(String(err)),
            onConfirm: async () => {
              await apiDelete(`/api/v1/plugins/${encodeURIComponent(name)}`);
              await loadExtensions();
              rerenderActive();
            },
          });
          return;
        }
        await loadExtensions(); rerenderActive();
      }
      return;
    }

    const preset = target.closest<HTMLElement>("[data-mcp-preset]")?.dataset.mcpPreset;
    if (preset) {
      // Prefill the MCP add form with the selected preset.
      const form = document.querySelector<HTMLFormElement>("#mcp-form");
      if (form) {
        const nameInput = form.querySelector<HTMLInputElement>("#mcp-name, [name='name']");
        const cmdInput = form.querySelector<HTMLInputElement>("#mcp-command, [name='command']");
        const transportSel = form.querySelector<HTMLSelectElement>("#mcp-transport, [name='transport']");
        if (nameInput) nameInput.value = preset;
        if (transportSel) { transportSel.value = "stdio"; transportSel.dispatchEvent(new Event("change", { bubbles: true })); }
        if (cmdInput) cmdInput.value = `fcode internal-mcp ${preset.replace(/^fcode-/, "")}`;
        form.scrollIntoView({ block: "nearest" });
        nameInput?.focus();
      }
      return;
    }

    const localeBtn = target.closest<HTMLElement>("[data-set-locale]")?.dataset.setLocale;
    if (isLocale(localeBtn)) {
      await switchLocale(localeBtn);
      rerenderActive();
      renderChat();
      return;
    }
    const tabBtn = target.closest<HTMLElement>("[data-settings]")?.dataset.settings;
    if (tabBtn && SETTINGS_SECTIONS.includes(tabBtn as SettingsSection)) {
      state.settingsSection = tabBtn as SettingsSection;
      if (tabBtn === "telemetry") await loadTelemetrySummary();
      if (tabBtn === "about") await fetchSystemInfo();
      if (tabBtn === "plugins" || tabBtn === "skills") await loadExtensions();
      if (tabBtn === "providers") await loadProvidersManage();
      rerenderActive();
      return;
    }
    const wizardPreset = target.closest<HTMLElement>("[data-wizard-preset]")?.dataset.wizardPreset;
    if (wizardPreset) {
      openWizardDialog(wizardPreset);
      return;
    }
    if (action === "delete-provider") {
      const pid = actionEl?.dataset.providerId ?? "";
      if (pid) {
        showConfirmModal({
          title: t("wizard.deleteConfirmTitle"),
          message: t("wizard.deleteConfirmMessage", { provider: pid }),
          confirmLabel: t("common.delete"),
          onError: (err) => toast(String(err)),
          onConfirm: async () => {
            await apiDelete(`/api/v1/providers/${encodeURIComponent(pid)}`);
            await refreshCatalog();
            await loadProvidersManage();
            rerenderActive();
            toast(t("wizard.deleted"));
          },
        });
      }
      return;
    }
    if (action === "about-copy-system-info") {
      await fetchSystemInfo();
      const copied = await copySystemInfo();
      toast(copied ? t("settings.aboutCopied") : t("settings.aboutCopyFailed"));
      rerenderActive();
      return;
    }
    if (action === "about-release-notes") {
      await fetchUpdateStatus(false);
      openReleaseNotesModal(state.updateStatus ?? undefined);
      return;
    }
    if (action === "about-report-bug") {
      await fetchSystemInfo();
      try {
        const res = await apiPost<Json>("/api/v1/telemetry/bug-report", {
          title: `Bug report: fcode v${String((state.systemInfo as any)?.version ?? state.version).replace(/^v/i, "")}`,
          notes: systemInfoMarkdown(),
        });
        const githubUrl = String(res.github_url ?? "");
        if (githubUrl) {
          await openExternalUrl(githubUrl);
          toast(t("settings.aboutReportOpened"));
        } else {
          toast(t("settings.aboutReportFailed"));
        }
      } catch {
        toast(t("settings.aboutReportFailed"));
      }
      return;
    }
    if (action === "about-check-updates") {
      await fetchUpdateStatus(true);
      openUpdaterModalDialog();
      return;
    }
    if (target.closest("[data-update-notes]")) {
      await fetchUpdateStatus(false);
      openReleaseNotesModal(state.updateStatus ?? undefined);
      return;
    }
    if (target.closest("[data-update-check]")) {
      await fetchUpdateStatus(true);
      rerenderActive();
      return;
    }
    if (target.closest("[data-update-apply]")) {
      await applyUpdate();
      rerenderActive();
      return;
    }
    if (target.closest("[data-update-restart]")) {
      await restartToUpdate();
      rerenderActive();
      return;
    }

    if (!action) return;

    if (await handleSharedShellAction(action, actionEl, target, mainViews, { toast, onAfterChange: rerenderActive })) {
      return;
    }

    if (action === "toggle-mcp-add") {
      const form = document.querySelector<HTMLElement>("#mcp-form");
      if (form) { form.hidden = !form.hidden; if (!form.hidden) form.querySelector<HTMLInputElement>("input,select,textarea")?.focus(); }
      return;
    }
    if (action === "open-settings-hub") {
      state.settingsSection = "general";
      showShellView("settings");
      return;
    }
    if (action === "open-automations" || action === "open-automations-studio") {
      showShellView("automations");
      return;
    }
    if (action === "close-automations-studio") {
      state.automationDraft = null;
      rerenderActive();
      return;
    }
    if (action === "open-importer-modal") {
      openImporterModal((msg) => { toast(msg); void refreshCatalog().then(rerenderActive); });
      return;
    }
    if (action === "telemetry-bug-report") {
      const res = await apiPost<Json>("/api/v1/telemetry/bug-report", {});
      const markdown = String(res.markdown ?? "");
      if (markdown) { try { await navigator.clipboard?.writeText(markdown); toast(t("telemetry.issueCopied")); } catch { /* ignore */ } }
      const githubUrl = String(res.github_url ?? "");
      const preview = markdown.length > 4000 ? `${markdown.slice(0, 4000)}\n…` : markdown;
      showModal(`<h2>Bug report preview</h2><p>Secrets and absolute paths are scrubbed before anything is shared.</p><pre class="bug-report-preview" data-markdown="${escapeHtml(markdown)}">${escapeHtml(preview || "No bug report body was returned.")}</pre><div class="modal-actions">${githubUrl ? `<a class="primary-button" href="${escapeHtml(githubUrl)}" target="_blank" rel="noopener noreferrer">Open GitHub Issue</a>` : ""}<button type="button" class="ghost-button" data-action="bug-report-copy">${escapeHtml(t("toast.copied"))}</button><button type="button" class="primary-button" data-close-modal="1">${escapeHtml(t("common.close"))}</button></div>`);
      return;
    }
    if (action === "toggle-mascot-animation") {
      state.formal = !state.formal;
      localStorage.setItem("fcode-formal", state.formal ? "1" : "0");
      applyTheme();
      await patchSettings({ formal_mascot: state.formal });
      rerenderActive();
      return;
    }
    if (action === "open-raw-config") {
      const kind = actionEl?.dataset.configKind ?? target.closest<HTMLElement>("[data-config-kind]")?.dataset.configKind ?? "mcp";
      await openRawConfigModal(kind, toast);
      return;
    }
    if (action === "open-config-folder") {
      const kind = actionEl?.dataset.configKind ?? target.closest<HTMLElement>("[data-config-kind]")?.dataset.configKind ?? "mcp";
      const scope = actionEl?.dataset.configScope ?? "global";
      const targetKind = kind === "mcp"
        ? "mcp_folder"
        : kind === "skills"
          ? (scope === "workspace" ? "skills_workspace" : "skills_global")
          : kind === "plugins"
            ? (scope === "workspace" ? "plugins_workspace" : "plugins_global")
            : kind;
      await openConfigTarget(targetKind, toast, { cwd: state.cwd });
      return;
    }
    if (action === "refresh-memory") { await loadMemory(); rerenderActive(); return; }
    if (action === "memory-delete") {
      const id = actionEl?.dataset.id ?? "";
      if (id) {
        await apiDelete(`/api/v1/memory/${encodeURIComponent(id)}`);
        await loadMemory();
        toast(t("memory.deleted"));
        rerenderActive();
      }
      return;
    }
    if (action === "open-provider-wizard") {
      const providerId = target.closest<HTMLElement>("[data-provider-id]")?.dataset.providerId;
      await loadProvidersManage();
      openWizardDialog(providerId);
      return;
    }
    if (action === "set-default-model") {
      const model = target.closest<HTMLElement>("[data-model]")?.dataset.model;
      if (model) { await switchModel(model); rerenderActive(); }
      return;
    }
    } catch (error) {
      toast(String(error));
    }
  });

  mainViews.addEventListener("input", (event) => {
    const target = event.target as HTMLElement;
    if (target.matches("[data-models-search]")) {
      state.modelCatalogFilter = (target as HTMLInputElement).value;
      rerenderActivePreservingInput(target as HTMLInputElement);
      return;
    }
    if (target.matches("[data-memory-search]")) {
      state.memoryFilter = (target as HTMLInputElement).value;
      rerenderActivePreservingInput(target as HTMLInputElement);
      return;
    }
    if (target.matches("[data-provider-catalog-search]")) {
      state.providerCatalogFilter = (target as HTMLInputElement).value;
      rerenderActivePreservingInput(target as HTMLInputElement);
      return;
    }
  });
  mainViews.addEventListener("change", async (event) => {
    const target = event.target as HTMLElement;
    try {
      if (target.matches("[data-setting='theme']")) {
        const val = (target as HTMLSelectElement).value;
        if (!THEME_OPTIONS.some((option) => option.id === val)) return;
        state.theme = val as ThemeId;
        applyTheme();
        await patchSettings({ theme: state.theme });
        return;
      }
      if (target.matches("[data-setting='diagnostics_enabled']")) {
        const checked = (target as HTMLInputElement).checked;
        state.diagnosticsEnabled = checked;
        await updateDiagnostics(checked);
        return;
      }
      if (target.matches("[data-setting='crash_reports_enabled']")) {
        const checked = (target as HTMLInputElement).checked;
        const previous = state.crashReportsEnabled;
        state.crashReportsEnabled = checked;
        const saved = await patchSettings({ crash_reports_enabled: checked });
        if (!saved) {
          state.crashReportsEnabled = previous;
          toast(t("error.saveFailed", { name: t("settings.section.privacy") }));
        } else {
          toast(t("toast.settingsSaved"));
        }
        rerenderActive();
        return;
      }
      if (target.matches("[data-update-channel]")) {
        const raw = (target as HTMLSelectElement).value;
        const value = raw === "preview" || raw === "rc" ? raw : "stable";
        state.updateChannel = value;
        await patchSettings({ update_channel: value });
        await fetchUpdateStatus(true);
        rerenderActive();
        return;
      }
      if (target.matches("[data-update-auto-download]")) {
        const checked = (target as HTMLInputElement).checked;
        state.updateAutoDownload = checked;
        await patchSettings({ update_auto_download_enabled: checked });
        await fetchUpdateStatus(true);
        rerenderActive();
        return;
      }
      if (target.matches("[data-setting='mascot_enabled']")) {
        state.formal = !(target as HTMLInputElement).checked;
        localStorage.setItem("fcode-formal", state.formal ? "1" : "0");
        applyTheme();
        await patchSettings({ formal_mascot: state.formal });
        rerenderActive();
        return;
      }
      if (target.matches("[data-setting='max_agent_steps']")) {
        const parsed = Number.parseInt((target as HTMLInputElement).value, 10);
        const value = Number.isFinite(parsed) ? Math.max(4, Math.min(512, parsed)) : 64;
        state.maxAgentSteps = value;
        const saved = await patchSettings({ max_agent_steps: value });
        if (saved) toast(t("toast.settingsSaved"));
        rerenderActive();
        return;
      }
      if (target.matches("[data-setting='swarm_auto_routing']")) {
        const checked = (target as HTMLInputElement).checked;
        state.orchestratorMode = checked ? "auto" : "manual";
        localStorage.setItem("fcode-orchestrator", state.orchestratorMode);
        await patchSettings({ swarm_auto_routing: checked });
        rerenderActive();
        return;
      }
      if (target.matches("[data-models-ready-only]")) {
        state.modelCatalogReadyOnly = (target as HTMLInputElement).checked;
        rerenderActive();
        return;
      }
      const roleSel = target.closest<HTMLSelectElement>("[data-role-select]");
      if (roleSel) {
        const role = roleSel.dataset.roleSelect;
        if (role) {
          state.swarmRoleOverrides = { ...state.swarmRoleOverrides, [role]: roleSel.value };
          await patchSettings({ swarm_role_overrides: state.swarmRoleOverrides });
          rerenderActive();
        }
        return;
      }
      if (target.matches("#mcp-auth-mode, [data-mcp-auth-mode]")) {
        applyMcpAuthVisibility(target.closest<HTMLFormElement>("form"));
        return;
      }
    } catch (error) {
      toast(String(error));
    }
  });
  mainViews.addEventListener("submit", async (event) => {
    const form = event.target as HTMLFormElement;
    try {
      if (
        form.id.startsWith("automation-studio-nl-form") ||
        form.id === "plugin-create-form" ||
        form.id === "skill-create-form" ||
        form.id === "telemetry-otlp-form" ||
        form.id === "memory-search-form" ||
        form.id === "memory-remember-form" ||
        form.id === "mcp-form"
      ) {
        event.preventDefault();
        await handleSharedFormSubmit(form, {
          toast,
          onAfterChange: rerenderActive,
        });
        return;
      }
    } catch (error) {
      toast(String(error));
    }
  });
}
function bindOutsideClicks(): void {
  // FloatingController handles capture-phase outside-click dismissal for managed surfaces.
  document.addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    if (!target.closest(".model-picker")) {
      const m = document.querySelector<HTMLElement>("#model-menu");
      if (m && !m.hidden) closeFloatingSurface(m, false);
    }
  });
}
function bindSessionInfoChrome(): void {
  const anchor = $("#session-info-btn");
  anchor.addEventListener("click", () => toggleSessionInfo(anchor));
  bindSessionInfoEvents(toast);
}
export function bindEvents(showShellView: (view: ShellView) => void = () => {}): void {
  bindComposerEvents({ onCyclePermission: cyclePermission });
  bindContextMenus({ openRenameSessionDialog });
  bindModePicker();
  bindRepoPicker();
  bindEnvPicker();
  bindSidebarTabs(showShellView);
  bindModelPicker();
  bindWorkspaceChrome(showShellView);
  bindChatChrome(showShellView);
  bindInspectorChrome();
  bindUtilityChrome(showShellView);
  bindSessionInfoChrome();
  bindOutsideClicks();
  bindModalInteractions({ toast, applyTheme, renderAll: renderChat, startSwarm, openWorkspace });
  bindGlobalKeymap({
    newDraft,
    openNewWindow: () => { void openNewWindow(state.cwd || null, state.session); },
    toggleSidebar,
    toggleTerminal: () => void toggleTerminal(undefined, toast),
    cycleReasoning,
    openDiff,
    openSessions: () => { state.sideTab = "sessions"; renderSidePanel(); showShellView("chat"); $("#app").classList.remove("sidebar-collapsed"); },
    clearTranscript: () => { state.messages = []; state.diff = []; renderChat(); toast(t("chrome.transcriptCleared")); },
    setInspector,
    stopTurn,
    openSettingsHub: () => { void loadProvidersManage().then(loadTelemetrySummary).then(() => { state.settingsSection = "general"; showShellView("settings"); }); },
  });
}
