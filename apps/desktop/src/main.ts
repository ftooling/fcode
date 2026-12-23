// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Thin desktop application bootstrapper.

import "@xterm/xterm/css/xterm.css";
import "./styles.css";
import { daemonHealth, fetchWorkspaceInfo } from "./api/client";
import { refreshWordmark, startWordmark } from "./components/brand";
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
import { renderMemoryPage } from "./components/memory-view";
import { AppShellController, type ShellView } from "./ui/app-shell";
import { installWebViewContextMenuLockdown } from "./ui/webview-lockdown";
import {
  $,
  applyLocaleToChrome,
  applyTheme,
  bindEvents,
  renderChat,
  renderSidePanel,
  renderUpdatePill,
  renderWorkspaceTabs,
  setInspector,
  toast,
} from "./components/shell";
import { openRenameSessionDialog } from "./components/shell-events";
import { initTerminal, toggleTerminal } from "./components/terminal";
import { t } from "./i18n";
import { displayWorkspacePath, sessionDisplayTitle, workspaceName } from "./lib/format";
import {
  applyUpdate,
  fetchEnvironments,
  fetchSystemInfo,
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
  loadVerticals,
  loadWorkspaceFiles,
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
  void loadVerticals();

  const renderShellView = (view: ShellView = (state.activeView as ShellView) || "chat") => {
    state.activeView = view;
    const target = view === "memory" ? "memory" : view;
    const el = document.querySelector<HTMLElement>(`[data-shell-view="${target}"]`);
    if (!el) return;
    if (view === "chat") return;
    if (view === "automations") el.innerHTML = renderAutomationsPage(state as never);
    else if (view === "mcp") el.innerHTML = renderMcpPage(state as never);
    else if (view === "plugins") el.innerHTML = renderPluginsPage(state as never);
    else if (view === "models") el.innerHTML = renderModelsPage(state as never);
    else if (view === "settings") el.innerHTML = renderSettingsPage(state as never);
    else if (view === "memory") el.innerHTML = renderMemoryPage(state as never);
    refreshWordmark();
  };

  const viewTab = (view: ShellView): string => {
    if (view === "chat") return "sessions";
    if (view === "automations") return "schedules";
    return view;
  };
  const showShellView = (view: ShellView) => {
    const seq = ++state.viewSequence;
    state.activeView = view;
    state.sideTab = viewTab(view);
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
      if (view === "settings") void loadProvidersManage().then(loadTelemetrySummary).then(fetchSystemInfo).then(guardRender);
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
    renderUpdatePill,
    setInspector,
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
    openRenameSession: () => openRenameSessionDialog(),
    showShellView,
  });

  registerPaletteActions(() => [
    { id: "new-session", title: t("chrome.newSession"), hint: "Ctrl+N", run: newDraft },
    { id: "open-folder", title: t("chrome.openFolderMenu"), hint: t("palette.hint.workspace"), run: pickWorkspace },
    { id: "providers", title: t("wizard.title"), hint: t("palette.hint.providers"), run: openWizardDialog },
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
      run: () => loadProvidersManage().then(loadTelemetrySummary).then(fetchSystemInfo).then(openSettingsHubDialog),
    },
    {
      id: "import",
      title: t("settings.importProviders"),
      hint: "/import",
      run: () => openImporterModal(toast),
    },
    {
      id: "updates",
      title: t("updater.title"),
      hint: "/update",
      run: () => openUpdaterModal(() => fetchUpdateStatus(true), () => applyUpdate()),
    },
    {
      id: "artifacts",
      title: t("artifacts.title"),
      hint: "/artifacts",
      run: () => {
        state.artifactsOpen = true;
        renderChat();
        renderSidePanel();
        toast(state.artifacts.length > 0
          ? t("palette.artifactsCaptured", { count: state.artifacts.length })
          : t("palette.artifactsEmpty"));
      },
    },
    {
      id: "settings-mcp",
      title: `${t("settings.title")} · ${t("settings.tab.mcp")}`,
      hint: t("palette.hint.settings"),
      run: () => {
        state.settingsSection = "mcp";
        showShellView("mcp");
      },
    },
    { id: "swarm", title: t("swarm.start"), hint: t("palette.hint.mission"), run: () => showSwarmModal(startSwarm) },
    { id: "terminal", title: t("terminal.title"), hint: "Ctrl+`", run: () => toggleTerminal(undefined, toast) },
    {
      id: "theme",
      title: t("settings.theme"),
      hint: t("palette.hint.theme"),
      run: () => {
        state.theme = state.theme === "dark" ? "light" : state.theme === "light" ? "system" : "dark";
        applyTheme();
        void patchSettings({ theme: state.theme });
        toast(`${t("settings.theme")} · ${state.theme}`);
      },
    },
    { id: "help", title: t("palette.help"), hint: "/help", run: showHelpModal },
    ...state.sessions
      .filter((row) => !row.title.startsWith("swarm "))
      .slice(0, 30)
      .map((row) => ({
        id: `session:${row.id}`,
        title: sessionDisplayTitle(row.title, row.cwd ?? state.cwd, t("chrome.newSessionLower")),
        hint: t("palette.sessionHint"),
        run: () => switchSession(row.id),
      })),
  ]);

  mountBrandLockup($("#brand-lockup"));
  startWordmark([$("#wordmark") as HTMLElement], () => state.formal);
  startMascotAnimation(() => state.formal);
  applyTheme();
  applyLocaleToChrome();
  installWebViewContextMenuLockdown();
  bindImagePreviewClicks();
  bindEvents(showShellView);
  void bindDropTarget(renderChat, toast);
  initTerminal($("#terminal"));

  try {
    const info = await fetchWorkspaceInfo();
    state.cwd = String(info.cwd ?? "");
    state.branch = String(info.branch ?? "main");
    state.daemon = String(info.daemon ?? "");
    state.version = String(info.version ?? "1.0.6");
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
    await loadWorkspaceFiles();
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
