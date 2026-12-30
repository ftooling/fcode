// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Thin desktop application bootstrapper.

import "@xterm/xterm/css/xterm.css";
import "./styles.css";
import { listen } from "@tauri-apps/api/event";
import {
  acknowledgeUpdateLaunch,
  apiGet,
  apiPost,
  daemonHealth,
  describeError,
  fetchWorkspaceInfo,
  getRestoreState,
  getWindowContext,
  openNewWindow,
} from "./api/client";
import { commands } from "./bindings";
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
import { getLocale, setLocale, t } from "./i18n";
import { displayWorkspacePath, sessionDisplayTitle, workspaceName } from "./lib/format";
import { runSessionPollTick } from "./lib/tray-activity";
import { createStartupRestoreGate, createStartupSelection, withDaemonReconnect } from "./lib/startup-restore";
import { createTraySessionCoordinator } from "./lib/tray-session";
import {
  POPOVER_BODY_STYLE,
  buildPopoverSessions,
  filterResolvedApproval,
  loadPendingApproval,
  markApprovalDecided,
  POPOVER_RECENT_EVENT_LIMIT,
  type PendingApproval,
  type PopoverSession,
  type PopoverSessionStatus,
  type TrayEvent,
} from "./lib/tray-popover";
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

function popoverStatusLabel(status: PopoverSessionStatus): string {
  if (status === "running") return t("tray.status.running");
  if (status === "awaiting") return t("tray.status.awaitingApproval");
  return t("tray.status.idle");
}

function popoverButton(label: string, primary: boolean): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  button.style.cssText = [
    "font: inherit",
    "font-size: 12px",
    "padding: 5px 8px",
    "border-radius: 6px",
    "cursor: pointer",
    "border: 1px solid " + (primary ? "#3b82f6" : "#3f3f46"),
    "background: " + (primary ? "#2563eb" : "#27272a"),
    "color: #f4f4f5",
  ].join(";");
  return button;
}

async function fetchPendingApproval(
  sessionId: string,
  awaitingApproval: boolean,
): Promise<PendingApproval | null> {
  try {
    return await loadPendingApproval({
      awaitingApproval,
      fallbackSummary: t("approval.toolCallFallback"),
      fetchRecent: async () => {
        const page = await apiGet<{ events?: TrayEvent[] }>(
          `/api/v1/sessions/${encodeURIComponent(sessionId)}/events?tail=true&limit=${POPOVER_RECENT_EVENT_LIMIT}`,
        );
        return page.events ?? [];
      },
      fetchPage: async (afterSeq, limit) => {
        const page = await apiGet<{ events?: TrayEvent[] }>(
          `/api/v1/sessions/${encodeURIComponent(sessionId)}/events?after_seq=${afterSeq}&limit=${limit}`,
        );
        return page.events ?? [];
      },
    });
  } catch {
    return null;
  }
}

async function bootPopover(): Promise<void> {
  document.documentElement.classList.add("tray-popover");
  installWebViewContextMenuLockdown();
  document.body.innerHTML = "";
  document.body.style.cssText = POPOVER_BODY_STYLE;
  const root = document.createElement("main");
  root.style.cssText = [
    "font: 13px/1.4 system-ui, sans-serif",
    "padding: 10px",
    "display: flex",
    "flex-direction: column",
    "gap: 8px",
    "min-height: 100vh",
    "box-sizing: border-box",
  ].join(";");
  document.body.appendChild(root);

  const header = document.createElement("header");
  header.style.cssText = "display:flex;align-items:center;justify-content:space-between;gap:8px;";
  const heading = document.createElement("strong");
  heading.textContent = t("tray.popover.title");
  const refreshButton = popoverButton(t("tray.popover.refresh"), false);
  header.append(heading, refreshButton);
  const feedback = document.createElement("div");
  feedback.style.cssText = "font-size:12px;color:#a1a1aa;min-height:16px;";
  const list = document.createElement("div");
  list.style.cssText = "display:flex;flex-direction:column;gap:8px;";
  root.append(header, feedback, list);

  let loading = false;
  let feedbackTimer: number | undefined;
  let refresh: () => Promise<void> = async () => {};
  const setFeedback = (message: string) => {
    feedback.textContent = message;
    if (feedbackTimer !== undefined) window.clearTimeout(feedbackTimer);
    feedbackTimer = window.setTimeout(() => {
      feedback.textContent = "";
    }, 4000);
  };

  const sessionAction = async (action: "open" | "continue_tui", sessionId: string) => {
    const result = await commands.traySessionAction(action, sessionId).catch((error) => ({
      status: "error" as const,
      error: String(error),
    }));
    if (result.status === "error") {
      setFeedback(t("tray.popover.failed", { error: result.error }));
    }
  };

  const resolvedApprovals = new Set<string>();
  const renderApproval = async (
    container: HTMLElement,
    sessionId: string,
    awaitingApproval: boolean,
    refresh: () => Promise<void>,
  ) => {
    const pending = filterResolvedApproval(
      await fetchPendingApproval(sessionId, awaitingApproval),
      resolvedApprovals,
    );
    if (!pending) return;
    container.textContent = "";
    const label = document.createElement("div");
    label.textContent = t("tray.popover.approval", { summary: pending.summary });
    label.style.cssText = "font-size:12px;color:#fbbf24;margin-bottom:4px;word-break:break-word;";
    const row = document.createElement("div");
    row.style.cssText = "display:flex;gap:6px;flex-wrap:wrap;";
    // decision:
    const decisions: Array<[string, string, boolean]> = [
      [t("approval.allowOnce"), "approve", true],
      [t("approval.allowSession"), "approve_for_session", false],
      [t("approval.deny"), "deny", false],
    ];
    for (const [text, decision, primary] of decisions) {
      const button = popoverButton(text, primary);
      button.addEventListener("click", async () => {
        markApprovalDecided(container);
        try {
          await apiPost(`/api/v1/sessions/${encodeURIComponent(sessionId)}/approvals`, {
            approval_id: pending.approvalId,
            decision,
          });
          resolvedApprovals.add(pending.approvalId);
          setFeedback(t("tray.popover.approved"));
          await refresh();
        } catch (error) {
          setFeedback(t("tray.popover.failed", { error: String(error) }));
          for (const control of container.querySelectorAll("button")) {
            control.disabled = false;
          }
        }
      });
      row.appendChild(button);
    }
    container.append(label, row);
  };

  const renderSessions = (sessions: PopoverSession[]) => {
    list.textContent = "";
    if (sessions.length === 0) {
      const empty = document.createElement("div");
      empty.textContent = t("tray.popover.empty");
      empty.style.cssText = "font-size:12px;color:#a1a1aa;";
      list.appendChild(empty);
      return;
    }
    for (const session of sessions) {
      const card = document.createElement("section");
      card.style.cssText =
        "border:1px solid #27272a;border-radius:8px;padding:8px;background:#18181b;display:flex;flex-direction:column;gap:6px;";
      const status = document.createElement("div");
      status.textContent = popoverStatusLabel(session.status);
      status.style.cssText = "font-size:11px;color:#a1a1aa;";
      const title = document.createElement("div");
      title.textContent = session.title;
      title.style.cssText = "font-weight:600;word-break:break-word;";
      const actions = document.createElement("div");
      actions.style.cssText = "display:flex;gap:6px;flex-wrap:wrap;";
      const open = popoverButton(t("tray.action.openDesktop"), true);
      open.addEventListener("click", () => void sessionAction("open", session.id));
      const tui = popoverButton(t("tray.action.continueTui"), false);
      tui.addEventListener("click", () => void sessionAction("continue_tui", session.id));
      actions.append(open, tui);
      card.append(status, title, actions);
      if (session.status === "awaiting") {
        const approvalSlot = document.createElement("div");
        card.appendChild(approvalSlot);
        void renderApproval(approvalSlot, session.id, session.status === "awaiting", refresh);
      }
      list.appendChild(card);
    }
  };

  refresh = async (): Promise<void> => {
    if (loading) return;
    loading = true;
    try {
      if (list.childElementCount === 0) {
        setFeedback(t("tray.popover.loading"));
      }
      const data = await apiGet<{ sessions?: Array<Record<string, unknown>> }>("/api/v1/sessions");
      const sessions: PopoverSession[] = buildPopoverSessions(data.sessions ?? []);
      renderSessions(sessions);
      setFeedback("");
    } catch (error) {
      setFeedback(t("tray.popover.failed", { error: String(error) }));
    } finally {
      loading = false;
    }
  };

  refreshButton.addEventListener("click", () => void refresh());
  window.addEventListener("focus", () => void refresh());
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) void refresh();
  });
  void listen("tray-popover-refresh", () => {
    void refresh();
  }).catch(() => {});
  void listen<string>("tray-locale-changed", (event) => {
    const locale = String(event.payload ?? "").trim();
    if (locale !== "en" && locale !== "tr") return;
    setLocale(locale);
    heading.textContent = t("tray.popover.title");
    refreshButton.textContent = t("tray.popover.refresh");
    void refresh();
  }).catch(() => {});
  await refresh();
}

const DAEMON_CONNECT_ATTEMPTS = 100;
const DAEMON_CONNECT_POLL_MS = 150;

async function waitForDaemonHealth(): Promise<void> {
  let lastError: unknown = new Error("daemon did not become healthy");
  for (let attempt = 0; attempt <= DAEMON_CONNECT_ATTEMPTS; attempt += 1) {
    if (attempt > 0) {
      await new Promise((resolve) => window.setTimeout(resolve, DAEMON_CONNECT_POLL_MS));
    }
    try {
      await daemonHealth();
      return;
    } catch (error) {
      lastError = error;
    }
  }
  throw lastError;
}

async function boot(): Promise<void> {
  const startupEpoch = state.selectionEpoch;
  state.daemonConnecting = true;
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

  let workspaceRestored = false;
  const traySessions = createTraySessionCoordinator({
    isDaemonOnline: () => state.daemonOnline,
    isWorkspaceRestored: () => workspaceRestored,
    currentSession: () => state.session,
    selectionEpoch: () => state.selectionEpoch,
    switchSession: (sessionId) => switchSession(sessionId),
    ack: async (sessionId) => {
      await commands.trayAckPendingSession(sessionId);
    },
    reportError: (error) => {
      toast(describeError(error).message);
    },
  });
  void listen<string>("tray-open-session", (event) => {
    const sessionId = String(event.payload ?? "").trim();
    if (sessionId) void traySessions.request(sessionId);
  }).catch(() => {});
  const pendingTraySession = commands
    .trayTakePendingSession()
    .then(async (pending) => {
      const sessionId = String(pending ?? "").trim();
      if (sessionId) await traySessions.request(sessionId);
    })
    .catch(() => {});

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

  const startupSelection = createStartupSelection({
    startupEpoch,
    selectionEpoch: () => state.selectionEpoch,
    hasTrayRequest: () => traySessions.hasRequest(),
    routeWorkspace: windowRoute.cwd ? String(windowRoute.cwd) : null,
    currentWorkspace: () => state.cwd,
    openWorkspace: (path, options) =>
      openWorkspace(path, {
        preserveSelectionEpoch: true,
        selectionSource: "startup",
        guard: options?.guard,
      }),
    startupCandidates: () => {
      let storedActiveSession = "";
      try {
        storedActiveSession = localStorage.getItem("fcode-active-session") ?? "";
      } catch {
        storedActiveSession = "";
      }
      return [
        windowRoute.session_id,
        new URLSearchParams(location.search).get("session"),
        restoreState.active_session_id,
        storedActiveSession,
      ].filter((candidate): candidate is string => typeof candidate === "string" && candidate.trim() !== "");
    },
    hasSession: (sessionId) => state.sessions.some((row) => row.id === sessionId),
    currentSession: () => state.session,
    switchSession: (sessionId, options) =>
      switchSession(sessionId, {
        selectionSource: options?.selectionSource ?? "startup",
        guard: options?.guard,
      }),
    newDraft: (options) =>
      newDraft({
        selectionSource: options?.selectionSource ?? "startup",
        guard: options?.guard,
      }),
  });

  const startupGate = createStartupRestoreGate({
    checkDaemon: async () => {
      await waitForDaemonHealth();
    },
    restore: async () => {
      state.daemonConnecting = false;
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
      await startupSelection.restoreWorkspace();
      workspaceRestored = true;
    },
    onReady: async () => {
      await pendingTraySession;
      await traySessions.drain();
      await startupSelection.applyStartupSession();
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
    },
    onOffline: (error, final) => {
      if (final) workspaceRestored = true;
      state.daemonConnecting = false;
      state.daemonOnline = false;
      $("#daemon-dot").classList.remove("ready");
      $("#environment").textContent = t("sidebar.daemonOffline");
      renderChat();
      renderSidePanel();
      toast(`daemon offline: ${String(error)}`);
    },
    onFailure: (error) => {
      workspaceRestored = true;
      state.daemonConnecting = false;
      state.daemonOnline = false;
      $("#daemon-dot").classList.remove("ready");
      $("#environment").textContent = t("sidebar.daemonOffline");
      renderChat();
      renderSidePanel();
      toast(`workspace restore failed: ${String(error)}`);
    },
  });

  registerActionHooks(withDaemonReconnect({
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
  }, {
    startupGate,
    traySessions,
    invalidate: invalidateActiveRepoConfirmations,
  }));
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
  void commands.traySetLocale(getLocale()).catch(() => {});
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
      void commands.trayRefresh().catch(() => {});
    }
    wasHidden = hidden;
  };
  document.addEventListener("visibilitychange", syncVisibility);
  syncVisibility();

  // Keep background pollers active even if the daemon is offline at initial launch,
  // but skip non-essential UI churn while the window is hidden/minimized to tray.
  setInterval(() => {
    if (state.daemonOnline && traySessions.hasPending()) void traySessions.drain();
    runSessionPollTick({
      hidden: document.hidden,
      pending: Boolean(state.pending),
      approvalPending: state.approval?.state === "pending",
      poll: () => {
        void poll();
      },
    });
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

  void startupGate.run();
}

if (new URLSearchParams(location.search).get("popover") === "1") {
  void bootPopover();
} else {
  void boot();
}
