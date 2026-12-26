// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Thin desktop application bootstrapper.

import "@xterm/xterm/css/xterm.css";
import "./styles.css";
import {
  acknowledgeUpdateLaunch,
  daemonHealth,
  fetchWorkspaceInfo,
  getRestoreState,
  getWindowContext,
  openNewWindow,
} from "./api/client";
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
import { openWhatsNew, maybeOpenWhatsNewAfterUpgrade } from "./components/whats-new";
import { surfaceReportableError } from "./components/error-report";
import { THEME_OPTIONS } from "./lib/themes";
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
  invalidateActiveRepoConfirmations,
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
import { persistLocale, rememberWorkspace, saveWorkspaces, setStreamingRenderCallback, state } from "./state/store";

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
  window.addEventListener("error", (event) => {
    surfaceReportableError({
      message: event.message || "Uncaught renderer error",
      details: event.error instanceof Error ? (event.error.stack ?? event.error.message) : String(event.error ?? ""),
      context: "window-error",
    });
  });
  window.addEventListener("unhandledrejection", (event) => {
    const reason = event.reason;
    surfaceReportableError({
      message: reason instanceof Error ? reason.message : String(reason ?? "Unhandled rejection"),
      details: reason instanceof Error ? (reason.stack ?? reason.message) : String(reason ?? ""),
      context: "unhandled-rejection",
    });
  });

  const restoreState = await getRestoreState().catch(() => ({} as Record<string, unknown>));
  const windowRoute = await getWindowContext().catch(() => ({} as { cwd?: string | null; session_id?: string | null }));
  const whatsNewQuery = new URLSearchParams(location.search).get("whatsnew");
  const storedUpdatedFrom = (() => {
    try {
      return localStorage.getItem("fcode-just-updated-from") ?? "";
    } catch {
      return "";
    }
  })();
  const justUpdatedFrom = String(restoreState.just_updated_from ?? "") || storedUpdatedFrom;
  if (typeof restoreState.locale === "string" && (restoreState.locale === "en" || restoreState.locale === "tr")) {
    persistLocale(restoreState.locale);
  }
  if (
    typeof restoreState.theme === "string"
    && THEME_OPTIONS.some((option) => option.id === restoreState.theme)
  ) {
    state.theme = restoreState.theme as typeof state.theme;
    try {
      localStorage.setItem("fcode-theme", state.theme);
    } catch {
      // ignore storage failures
    }
  }
  if (Array.isArray(restoreState.workspaces) && restoreState.workspaces.length > 0) {
    const restored = (restoreState.workspaces as Array<Record<string, unknown>>)
      .filter((entry) => entry && typeof entry.path === "string")
      .map((entry) => ({
        path: String(entry.path),
        name: String(entry.name ?? String(entry.path).split(/[\\/]/).filter(Boolean).pop() ?? "workspace"),
        pinned: Boolean(entry.pinned),
        lastUsed: Number(entry.lastUsed) || Date.now(),
      }));
    if (restored.length > 0) {
      state.workspaces = restored.slice(0, 12);
      saveWorkspaces();
    }
  }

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
    onDaemonConnectionChanged: () => invalidateActiveRepoConfirmations(),
  });
  setStreamingRenderCallback(renderChat);

  registerPaletteActions(() => [
    { id: "new-session", title: t("chrome.newSession"), hint: "Ctrl+N", run: newDraft },
    {
      id: "new-window",
      title: t("chrome.newWindow"),
      hint: "Ctrl+Shift+N",
      run: () => openNewWindow(state.cwd || null, state.session),
    },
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
    if (state.daemon) window.__FCODE_DAEMON_URL__ = state.daemon;
    state.version = String(info.version ?? state.version);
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

  let wasHidden = document.hidden;
  const syncVisibility = () => {
    const hidden = document.hidden;
    document.body.classList.toggle("window-hidden", hidden);
    if (wasHidden && !hidden) {
      // Catalog health checks were suspended while hidden; clear cached child
      // repository confirmations so a daemon restart forces reconfirmation.
      invalidateActiveRepoConfirmations();
      void refreshCatalog();
    }
    wasHidden = hidden;
  };
  document.addEventListener("visibilitychange", syncVisibility);
  syncVisibility();

  // Keep background pollers active even if the daemon is offline at initial launch,
  // but skip non-essential UI churn while the window is hidden/minimized to tray.
  setInterval(() => {
    if (document.hidden && !state.pending) return;
    void poll();
  }, 900);
  setInterval(() => {
    if (document.hidden) return;
    void refreshCatalog();
  }, 3500);
  setInterval(() => {
    if (document.hidden) return;
    if (state.sideTab === "schedules" || state.activeView === "automations") {
      void refreshSchedules();
    }
  }, 8000);
  setInterval(() => {
    if (document.hidden) return;
    const phase = state.updateProgress?.phase;
    if (phase === "downloading" || phase === "checking") {
      const signature = `${phase}:${state.updateProgress?.percent ?? 0}`;
      void fetchUpdateStatus(false).then(() => {
        const next = `${state.updateProgress?.phase ?? ""}:${state.updateProgress?.percent ?? 0}`;
        if (next !== signature && state.activeView === "settings") {
          (window as unknown as { __fcodeRenderShellView?: () => void }).__fcodeRenderShellView?.();
        }
      });
    }
  }, 1200);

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
    if (windowRoute.cwd && String(windowRoute.cwd) !== state.cwd) {
      await openWorkspace(String(windowRoute.cwd));
    }
    let storedActiveSession = "";
    try {
      storedActiveSession = localStorage.getItem("fcode-active-session") ?? "";
    } catch {
      storedActiveSession = "";
    }
    const linked = windowRoute.session_id
      || new URLSearchParams(location.search).get("session")
      || restoreState.active_session_id
      || storedActiveSession;
    if (typeof linked === "string" && linked && state.sessions.some((row) => row.id === linked)) {
      await switchSession(linked);
    } else {
      newDraft();
    }
    // Initial main-view render.
    renderShellView("chat");
    await loadMemory();
    renderSidePanel();
    renderInspectorView(startSwarm);
    const acknowledged = () => {
      void acknowledgeUpdateLaunch();
    };
    if (whatsNewQuery === "force") {
      openWhatsNew({
        version: state.version,
        remoteNotes: state.updateStatus?.notes ?? undefined,
        onDismiss: acknowledged,
      });
    } else if (whatsNewQuery) {
      maybeOpenWhatsNewAfterUpgrade(whatsNewQuery, acknowledged);
    } else if (justUpdatedFrom) {
      maybeOpenWhatsNewAfterUpgrade(justUpdatedFrom, acknowledged);
    }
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
