// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Thin desktop application bootstrapper.

import "@xterm/xterm/css/xterm.css";
import "./styles.css";
import { daemonHealth, fetchWorkspaceInfo } from "./api/client";
import { startWordmark } from "./components/brand";
import { mountBrandLockup } from "./components/brand-lockup";
import { registerPaletteActions } from "./components/command-palette";
import {
  bindDropTarget,
  openAutomationsStudioDialog,
  openSettingsHubDialog,
  openWizardDialog,
  renderInspectorView,
} from "./components/inspector-and-admin";
import { startMascotAnimation } from "./components/mascot";
import { bindImagePreviewClicks } from "./components/lightbox";
import { closeModal, showHelpModal, showManualPathModal, showSwarmModal } from "./components/modals";
import { openImporterModal } from "./components/importer-modal";
import { renderOnboardingModal } from "./components/onboarding-wizard";
import { openUpdaterModal } from "./components/updater-modal";
import { renderAutomationsPage } from "./components/automations";
import { renderMcpPage, renderModelsPage, renderSettingsPage } from "./components/settings-view";
import { renderPluginsPage } from "./components/plugins-view";
import { AppShellController, type ShellView } from "./ui/app-shell";
import {
  $,
  applyLocaleToChrome,
  applyTheme,
  bindEvents,
  renderChat,
  renderSidePanel,
  renderWorkspaceTabs,
  toast,
} from "./components/shell";
import { initTerminal, toggleTerminal } from "./components/terminal";
import { t } from "./i18n";
import { displayWorkspacePath, escapeHtml, workspaceName, type Json } from "./lib/format";
import {
  applyUpdate,
  fetchEnvironments,
  fetchUpdateStatus,
  fetchWorkspaceRepos,
  loadEvents,
  loadExtensions,
  loadMemory,
  loadProvidersManage,
  loadProviderCatalog,
  loadSessionSummary,
  loadSwarm,
  loadTelemetrySummary,
  newDraft,
  openWorkspace,
  patchSettings,
  pickWorkspace,
  refreshCatalog,
  refreshMcp,
  refreshSchedules,
  registerActionHooks,
  startSwarm,
  switchSession,
  syncEnvironmentForWorkspace,
  syncSettingsFromDaemon,
  syncWindowTitle,
} from "./state/actions";
import { rememberWorkspace, state } from "./state/store";

async function poll(): Promise<void> {
  if (state.polling) return;
  state.polling = true;
  try {
    if (state.session) {
      await loadEvents();
      await loadSessionSummary();
    }
    await loadSwarm();
  } catch {
    // Daemon may be restarting; retry cleanly.
  } finally {
    state.polling = false;
  }
}

async function boot(): Promise<void> {
  const shell = new AppShellController({ root: document, initialView: "chat" });
  (window as unknown as { __fcodeShell?: AppShellController }).__fcodeShell = shell;

  const renderMemoryPage = () => {
    const el = document.querySelector<HTMLElement>('[data-shell-view="memory"]');
    if (!el) return;
    const ws = escapeHtml(workspaceName(state.cwd) || "Workspace");
    const rows = state.memory
      .map((item: Json) => {
        const layer = escapeHtml(String(item.layer ?? "semantic"));
        const idTitle = escapeHtml(String(item.id ?? ""));
        const content = escapeHtml(String(item.content ?? ""));
        return `<div class="memory-item"><div class="meta" title="${idTitle}">${layer}</div><div class="content">${content}</div></div>`;
      })
      .join("");
    el.innerHTML = `<div class="shell-page memory-page"><div class="settings-row"><div><h2>${ws} Memory</h2><p class="hint">Semantic memory stored for this workspace.</p></div><button type="button" class="ghost-button" data-action="refresh-memory">Refresh</button></div><div class="memory-list">${rows || `<div class="empty">No memory entries yet.</div>`}</div></div>`;
  };

  const renderShellView = (view: ShellView = (state.activeView as ShellView) || "chat") => {
    state.activeView = view;
    const target = view === "memory" ? "memory" : view;
    const el = document.querySelector<HTMLElement>(`[data-shell-view="${target}"]`);
    if (!el) return;
    if (view === "chat") return;
    if (view === "automations") el.innerHTML = `<div class="shell-page automations-page">${renderAutomationsPage(state as never)}</div>`;
    else if (view === "mcp") el.innerHTML = `<div class="shell-page mcp-page">${renderMcpPage(state as never)}</div>`;
    else if (view === "plugins") el.innerHTML = `<div class="shell-page plugins-page">${renderPluginsPage(state as never)}</div>`;
    else if (view === "models") el.innerHTML = `<div class="shell-page models-page">${renderModelsPage(state as never)}</div>`;
    else if (view === "settings") el.innerHTML = `<div class="shell-page settings-page">${renderSettingsPage(state as never)}</div>`;
    else if (view === "memory") renderMemoryPage();
  };

  const showShellView = (view: ShellView) => {
    const seq = ++state.viewSequence;
    state.activeView = view;
    state.sideTab = view === "chat" ? "sessions" : view;
    const guardRender = () => {
      if (state.viewSequence === seq && state.activeView === view) {
        renderShellView(view);
      }
    };
    if (view !== "chat") {
      // Ensure data for the page is fresh without letting stale async loads overwrite newer navigation.
      if (view === "automations") void refreshSchedules().then(guardRender);
      if (view === "mcp") void refreshMcp().then(guardRender);
      if (view === "plugins") void loadExtensions().then(guardRender);
      if (view === "models") void refreshCatalog().then(guardRender);
      if (view === "settings") void loadProvidersManage().then(loadTelemetrySummary).then(guardRender);
      if (view === "memory") void loadMemory().then(guardRender);
    }
    shell.show(view);
    renderShellView(view);
    renderSidePanel();
  };
  (window as unknown as { __fcodeShowShellView?: (v: ShellView) => void }).__fcodeShowShellView = showShellView;
  (window as unknown as { __fcodeRenderShellView?: () => void }).__fcodeRenderShellView = () => renderShellView((state.activeView as ShellView) || "chat");

  registerActionHooks({
    renderChat,
    renderSidePanel,
    renderInspector: () => renderInspectorView(startSwarm),
    renderWorkspaceTabs,
    applyTheme,
    applyLocaleToChrome,
    toast,
    openProviderWizard: () => {
      void loadProviderCatalog().then(() => openWizardDialog());
    },
    openSettingsHub: openSettingsHubDialog,
    openAutomationsStudio: openAutomationsStudioDialog,
    showHelp: showHelpModal,
    showManualPath: () => showManualPathModal(openWorkspace),
    showSwarmModal: () => showSwarmModal(startSwarm),
    closeModal,
  });

  registerPaletteActions(() => [
    { id: "new-session", title: "New draft session", hint: "Ctrl+N", run: newDraft },
    { id: "open-folder", title: "Open folder", hint: "workspace", run: pickWorkspace },
    { id: "providers", title: t("wizard.title"), hint: "providers", run: openWizardDialog },
    {
      id: "automations",
      title: t("automation.title"),
      hint: "/automations",
      run: () => refreshSchedules().then(openAutomationsStudioDialog),
    },
    {
      id: "settings-hub",
      title: t("settings.title"),
      hint: "Ctrl+,",
      run: () => loadProvidersManage().then(loadTelemetrySummary).then(openSettingsHubDialog),
    },
    {
      id: "import",
      title: "1-Click AI Config Import",
      hint: "/import",
      run: () => openImporterModal(toast),
    },
    {
      id: "updates",
      title: "Software updates",
      hint: "/update",
      run: () => openUpdaterModal(() => fetchUpdateStatus(true), () => applyUpdate()),
    },
    {
      id: "artifacts",
      title: "Design artifacts drawer",
      hint: "/artifacts",
      run: () => {
        state.artifactsOpen = true;
        renderChat();
        renderSidePanel();
        toast(state.artifacts.length > 0
          ? `artifacts · ${state.artifacts.length} captured`
          : "no artifacts captured in this session yet");
      },
    },
    {
      id: "settings-mcp",
      title: "Settings · MCP servers",
      hint: "settings",
      run: () => {
        state.settingsSection = "mcp";
        showShellView("mcp");
      },
    },
    { id: "swarm", title: t("swarm.start"), hint: "mission", run: () => showSwarmModal(startSwarm) },
    { id: "terminal", title: t("terminal.title"), hint: "Ctrl+`", run: () => toggleTerminal(undefined, toast) },
    {
      id: "theme",
      title: t("settings.theme"),
      hint: "theme",
      run: () => {
        state.theme = state.theme === "dark" ? "light" : state.theme === "light" ? "system" : "dark";
        applyTheme();
        void patchSettings({ theme: state.theme });
        toast(`theme · ${state.theme}`);
      },
    },
    { id: "help", title: "Keyboard and command help", hint: "/help", run: showHelpModal },
  ]);

  mountBrandLockup($("#brand-lockup"));
  startWordmark([$("#wordmark") as HTMLElement], () => state.formal);
  startMascotAnimation(() => state.formal);
  applyTheme();
  applyLocaleToChrome();
  bindImagePreviewClicks();
  bindEvents(showShellView);
  void bindDropTarget(renderChat, toast);
  initTerminal($("#terminal"));

  try {
    const info = await fetchWorkspaceInfo();
    state.cwd = String(info.cwd ?? "");
    state.branch = String(info.branch ?? "main");
    state.daemon = String(info.daemon ?? "");
    state.version = String(info.version ?? "1.0.1");
    $("#workspace-name").textContent = workspaceName(state.cwd) || t("sidebar.chooseFolder");
    $("#workspace-path").textContent = state.cwd ? displayWorkspacePath(state.cwd) : "";
    $("#branch").textContent = state.branch;
    $("#version").textContent = `v${state.version}`;
    if (state.cwd) rememberWorkspace(state.cwd);
    renderWorkspaceTabs();
    await syncEnvironmentForWorkspace(state.cwd);
    renderChat();
  } catch (error) {
    toast(`workspace info failed: ${String(error)}`);
  }

  // Keep background pollers active even if the daemon is offline at initial launch.
  setInterval(() => { void poll(); }, 900);
  setInterval(() => { void refreshCatalog(); }, 3500);
  setInterval(() => {
    if (state.sideTab === "schedules" || state.activeView === "automations") {
      void refreshSchedules();
    }
  }, 8000);

  try {
    await daemonHealth();
    state.daemonOnline = true;
    await syncSettingsFromDaemon();
    await refreshCatalog();
    await refreshSchedules();
    await refreshMcp();
    await loadExtensions();
    syncWindowTitle();
    if (state.cwd) await fetchWorkspaceRepos(state.cwd);
    await fetchEnvironments();
    await syncEnvironmentForWorkspace(state.cwd);
    void fetchUpdateStatus(false);
    const scenario = new URLSearchParams(location.search).get("scenario");
    const onboardingDone = localStorage.getItem("fcode-onboarding-done") === "1";
    if (scenario === "onboarding" || (!state.onboardingCompleted && !onboardingDone && !scenario)) {
      renderOnboardingModal({
        onThemeChange: (id) => {
          state.theme = id;
          applyTheme();
        },
        onOpenImporter: () => openImporterModal((msg) => toast(msg)),
        onConnectProvider: () => {
          void loadProviderCatalog().then(() => openWizardDialog());
        },
        onComplete: () => {
          renderChat();
        },
      });
    }
    const linked = new URLSearchParams(location.search).get("session");
    if (linked) {
      await switchSession(linked);
    } else {
      newDraft();
    }
    // Initial main-view render.
    renderShellView("chat");
    await loadMemory();
    renderSidePanel();
    renderInspectorView(startSwarm);
  } catch (error) {
    state.daemonOnline = false;
    $("#daemon-dot").classList.remove("ready");
    $("#environment").textContent = t("sidebar.daemonOffline");
    renderChat();
    renderSidePanel();
    toast(`daemon offline: ${String(error)}`);
  }
}

void boot();
