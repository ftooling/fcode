// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shell chrome: theme/locale application, workspace/model menus, chat,
//! left sidebar and the standalone artifacts drawer.

import { approvalMarkup } from "./approval";
import { surfaceReportableError } from "./error-report";
import { refreshWordmark, setActivity } from "./brand";
import {
  renderBusyRow,
  renderMessageElement,
  resetChatViewState,
  setToolCardOpen,
  setToolGroupOpen,
} from "./chat";
import type { MessageView } from "../state/types";
import { renderAttachmentsMarkup, renderQueueMarkup } from "./composer";
import { setMascotExpression } from "./mascot";
import { projectTreeMarkup } from "./project-tree";
import { applyTerminalTheme } from "./terminal";
import { renderWelcomeMarkup } from "./welcome";
import { renderPanelSlot, renderStatusPillsMarkup } from "./vertical-panels";
import { applyVerticalAccent } from "../state/actions-vertical";
import { startWorking, stopWorking, updateWorking } from "./working";
import { bindArtifactsPanelEvents, extractArtifactsFromMarkdown, renderArtifactsPanel } from "./artifacts-panel";
import { getLocaleDirection, t } from "../i18n";
import { displayWorkspacePath, escapeHtml, humanStatus, normalizeVerificationStatus, sessionDisplayTitle, statusClass, workspaceName } from "../lib/format";
import { computeWindowTitle } from "../state/actions-context";
import { activityForState, collapsedProjects, resolvedTheme, resolvedThemeId, state } from "../state/store";
import type { PermissionMode, UiState } from "../state/types";

let toastTimer = 0;
let inspectorReturnFocus: HTMLElement | null = null;
let drawerSignature = "";
const extractedText = new WeakMap<object, string>();
const renderedHtml = new WeakMap<Element, string>();

/** Replace innerHTML only when the markup changed so polling never resets hover or focus. */
function setHtmlIfChanged(element: Element | null, html: string): void {
  if (!element) return;
  if (renderedHtml.get(element) === html) return;
  renderedHtml.set(element, html);
  element.innerHTML = html;
}

export function $<T extends HTMLElement = HTMLElement>(selector: string): T {
  const element = document.querySelector<T>(selector);
  if (!element) throw new Error(`missing element ${selector}`);
  return element;
}

function q<T extends HTMLElement = HTMLElement>(selector: string): T | null {
  return document.querySelector<T>(selector);
}

/**
 * Human label for the active runtime environment: `WSL · <distro>`,
 * `SSH · <alias>`, or `This Computer` for the local machine.
 */
export function activeEnvironmentLabel(source: Pick<UiState, "activeEnvironmentId" | "discoveredEnvironments"> = state): string {
  const id = source.activeEnvironmentId;
  const env = source.discoveredEnvironments.find((item) => item.id === id);
  if (!env) {
    if (!id || id === "local") return t("sidebar.thisComputer");
    if (id.startsWith("wsl:")) return `${t("env.wsl")} · ${id.slice(4) || id}`;
    if (id.startsWith("ssh:")) return `${t("env.ssh")} · ${id.slice(4) || id}`;
    return id;
  }
  if (env.kind === "local") return t("sidebar.thisComputer");
  if (env.kind === "wsl") {
    return `${t("env.wsl")} · ${env.distro || env.name}`;
  }
  if (env.kind === "ssh") {
    const target = env.name || [env.user, env.host].filter(Boolean).join("@") || t("env.ssh");
    return `${t("env.ssh")} · ${target}`;
  }
  return `${env.kind} · ${env.name}`;
}

/** Composer placeholder that always reflects the current workspace. */
export function composerPlaceholder(): string {
  return t("composer.placeholder", { name: workspaceName(state.cwd) || "fcode" });
}

function updateEnvironmentLabels(): void {
  const label = activeEnvironmentLabel(state);
  const envEl = q<HTMLElement>("#environment");
  if (envEl) {
    envEl.textContent = state.daemonConnecting
      ? t("status.connecting")
      : state.daemonOnline ? label : t("sidebar.daemonOffline");
  }
  const envDeck = q<HTMLElement>("#environment-deck");
  if (envDeck) envDeck.textContent = label;
}

export function toast(message: string): void {
  const el = $("#toast");
  el.textContent = message;
  el.hidden = false;
  const live = q<HTMLElement>("#live-status");
  if (live) live.textContent = message;
  surfaceReportableError({ message, context: "toast" });
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => { el.hidden = true; }, 4200);
}

export function applyTheme(): void {
  document.documentElement.dataset.theme = resolvedThemeId();
  document.body.classList.toggle("light", resolvedTheme() === "light");
  document.body.classList.toggle("reduce-motion", state.formal || window.matchMedia("(prefers-reduced-motion: reduce)").matches);
  localStorage.setItem("fcode-theme", state.theme);
  applyTerminalTheme();
  refreshWordmark();
  applyVerticalAccent();
}
export function applyLocaleToChrome(): void {
  document.documentElement.lang = state.locale;
  document.documentElement.dir = getLocaleDirection(state.locale);
  document.title = computeWindowTitle();
  const brandTag = document.querySelector<HTMLElement>(".brand-tag");
  if (brandTag) brandTag.textContent = t("brand.tagline");
  const labels: Array<[string, string]> = [
    ["#side-tabs [data-tab='sessions']", t("nav.sessions")], ["#side-tabs [data-tab='schedules']", t("nav.automations")],
    ["#side-tabs [data-tab='mcp']", t("settings.tab.mcp")], ["#side-tabs [data-tab='plugins']", t("nav.extensions")],
    ["#side-tabs [data-tab='models']", t("settings.tab.models")], ["#side-tabs [data-tab='memory']", t("nav.memory")],
    ["#side-tabs [data-tab='settings']", t("nav.settings")], ["#side-tabs [data-action='search']", t("nav.search")],
    [".tree-header span", t("sidebar.projects")], ["#tree-open", t("sidebar.openFolder")],
    ["#terminal-button", t("terminal.title")], ["#terminal-close", t("common.close")], ["#attach-button", t("chrome.attachButton")],
    ["#stop-button", t("chrome.stopButton")], ["#approval-indicator", t("chrome.awaitingApproval")], ["#working-bar .working-hint", t("composer.escInterrupt")],
    ["#inspector-tabs [data-panel='swarm']", t("chrome.mission")], ["#inspector-tabs [data-panel='diff']", t("chrome.diff")], ["#inspector-tabs [data-panel='memory']", t("chrome.memory")],
    ["#inspector-tabs [data-panel='notes']", t("chrome.notes")],
    ["#inspector-tabs [data-panel='snapshot']", t("chrome.terminal")], ["#terminal-tab-pty", t("chrome.terminal")], ["#terminal-tab-log", t("chrome.daemonLog")],
    ["#terminal-hint", t("chrome.ptyHint")], ["#artifacts-pill", t("artifacts.title")],
  ];
  for (const [sel, text] of labels) {
    const node = document.querySelector<HTMLElement>(sel);
    if (!node) continue;
    const icon = node.querySelector(".nav-icon");
    if (icon) {
      const sibling = icon.nextSibling;
      if (sibling) sibling.textContent = text;
    } else node.textContent = text;
  }
  const chromeAttrs: Array<[string, string]> = [
    ["#environment-pill-sidebar", t("chrome.runtimeEnvironment")],
    ["#theme-toggle", t("chrome.toggleTheme")],
    ["#sidebar-toggle", t("chrome.toggleSidebar")],
    ["#session-info-btn", t("chrome.sessionInfo")],
  ];
  for (const [sel, text] of chromeAttrs) {
    const node = document.querySelector<HTMLElement>(sel);
    if (!node) continue;
    node.title = text;
    node.setAttribute("aria-label", text);
  }
  const wsName = document.querySelector<HTMLElement>("#workspace-name");
  if (wsName && !state.cwd) wsName.textContent = t("sidebar.chooseFolder");
  const sessionTitle = document.querySelector<HTMLElement>("#session-title");
  if (sessionTitle) {
    sessionTitle.title = state.session ? t("session.renameHint") : "";
    if (!state.session) sessionTitle.textContent = t("chrome.newSessionLower");
  }
  const newSessionBtn = document.querySelector<HTMLElement>("#new-session");
  if (newSessionBtn) {
    newSessionBtn.title = t("chrome.newSession");
    newSessionBtn.setAttribute("aria-label", t("chrome.newSession"));
  }
  const sendBtn = document.querySelector<HTMLElement>("#send");
  if (sendBtn) {
    sendBtn.title = t("composer.send");
    sendBtn.setAttribute("aria-label", t("composer.send"));
  }
  const permPill = document.querySelector<HTMLElement>("#permission-pill");
  if (permPill) permPill.title = t("chrome.permissionTitle");
  const modelSearch = document.querySelector<HTMLInputElement>("#model-search");
  if (modelSearch) {
    modelSearch.placeholder = t("chrome.modelSearch");
    modelSearch.setAttribute("aria-label", t("chrome.modelSearch"));
  }
  const cmdInput = document.querySelector<HTMLInputElement>("#command-input");
  if (cmdInput) cmdInput.placeholder = t("chrome.palettePlaceholder");
  updateEnvironmentLabels();
  const prompt = document.querySelector<HTMLTextAreaElement>("#prompt");
  if (prompt) {
    prompt.placeholder = composerPlaceholder();
    prompt.setAttribute("aria-label", t("composer.promptLabel"));
  }
  const hint = document.querySelector<HTMLElement>(".composer-hints .hint");
  if (hint) hint.textContent = t("composer.hintLine");
  renderUpdatePill();
}

export function setInspector(open: boolean): void {
  const app = $("#app");
  const wasOpen = app.classList.contains("inspector-open");
  if (open && !wasOpen) inspectorReturnFocus = document.activeElement as HTMLElement | null;
  app.classList.toggle("inspector-open", open);
  $("#inspector-toggle").setAttribute("aria-expanded", String(open));
  $("#inspector-scrim").hidden = !open;
  if (open) { $("#inspector-body").scrollTop = 0; $("#inspector-close").focus(); }
  else {
    if (wasOpen) inspectorReturnFocus?.focus();
    inspectorReturnFocus = null;
  }
}

export function renderWorkspaceTabs(): void {
  $("#workspace-tabs").innerHTML = state.workspaces.slice(0, 4).map((e) => {
    const displayPath = displayWorkspacePath(e.path);
    const label = e.pinned ? t("workspace.pinned", { name: e.name }) : e.name;
    return `<button class="workspace-tab ${e.path === state.cwd ? "active" : ""}" data-workspace="${escapeHtml(e.path)}" title="${escapeHtml(displayPath)}" aria-label="${escapeHtml(label)}">${escapeHtml(e.name)}</button>`;
  }).join("");
}
/** Render the localized top-right update pill when a newer release exists. */
export function renderUpdatePill(): void {
  const pill = document.querySelector<HTMLButtonElement>("#update-pill");
  const label = document.querySelector<HTMLElement>("#update-pill-label");
  if (!pill || !label) return;
  const status = state.updateStatus;
  const progress = state.updateProgress;
  const available = Boolean(status && status.status === "update_available" && status.update_available);
  if (!available) {
    pill.hidden = true;
    label.textContent = "";
    pill.removeAttribute("title");
    pill.removeAttribute("aria-label");
    return;
  }
  const rawVersion = status?.latest_version ? String(status.latest_version) : "";
  const version = rawVersion ? (rawVersion.startsWith("v") ? rawVersion : `v${rawVersion}`) : "v?";
  const percent = Math.max(0, Math.min(100, Math.round(Number(progress?.percent ?? 0))));
  let text: string;
  let title: string;
  let mode = "available";
  if (progress?.phase === "downloading") {
    text = t("updater.pillDownloading", { percent });
    title = t("updater.downloading", { percent });
    mode = "downloading";
  } else if (progress?.phase === "ready_to_restart") {
    text = t("updater.pillReady", { version });
    title = t("updater.pillReadyTitle", { version });
    mode = "ready";
  } else if (state.updateReady) {
    text = t("updater.pillRestart");
    title = t("updater.pillReadyTitle", { version });
    mode = "ready";
  } else {
    text = t("updater.pillAvailable", { version });
    title = text;
  }
  pill.hidden = false;
  pill.dataset.updateVersion = version;
  pill.dataset.updateReady = String(mode === "ready");
  pill.dataset.updatePhase = mode;
  label.textContent = text;
  pill.title = title;
  pill.setAttribute("aria-label", title);
}

export function renderModelButton(): void {
  const model = state.model || t("chrome.chooseModel");
  const label = $("#model-button-label");
  label.textContent = model;
  label.dataset.modelLabel = model;
  const button = $("#model-button");
  button.title = `${model} · ${state.reasoning} · ${state.orchestratorMode}`;
  button.setAttribute("aria-label", t("chrome.modelAria", {
    model,
    effort: t("model.effort"),
    reasoning: state.reasoning,
    orchestrator: t("model.orchestrator"),
    mode: state.orchestratorMode,
  }));
}

const MODES: PermissionMode[] = ["ask", "plan", "auto-edit", "swarm-auto"];

function modeLabel(mode: PermissionMode): string {
  return t(`mode.${mode}.label`);
}

export function renderModeMenu(): void {
  const menu = q("#mode-menu");
  if (!menu) return;
  menu.innerHTML = `<div class="popover-title">${escapeHtml(t("chrome.permissionTitle"))}</div>${MODES.map((mode) => {
    const active = state.permissionMode === mode;
    return `<button type="button" class="mode-option ${active ? "active" : ""}" data-mode-option="${mode}" data-mode="${mode}" role="menuitemradio" aria-checked="${active}"><span class="mode-option-copy"><strong>${escapeHtml(modeLabel(mode))}</strong><small>${escapeHtml(t(`mode.${mode}.desc`))}</small></span><span class="mode-option-mark" aria-hidden="true">${active ? "✓" : ""}</span></button>`;
  }).join("")}`;
}

export function renderArtifactsDrawer(): void {
  const drawer = q("#artifacts-drawer");
  if (!drawer) return;
  if (!state.artifactsOpen) {
    drawer.hidden = true;
    drawer.innerHTML = "";
    drawerSignature = "";
    return;
  }
  const signature = `${state.artifacts.map((a) => `${a.id}:${a.version}`).join(",")}|${state.activeArtifactId ?? ""}|${state.locale}`;
  if (signature !== drawerSignature || !drawer.innerHTML) {
    drawerSignature = signature;
    const close = () => { state.artifactsOpen = false; renderArtifactsDrawer(); };
    drawer.innerHTML = renderArtifactsPanel(close, toast);
    bindArtifactsPanelEvents(drawer, close, toast);
  }
  drawer.hidden = false;
}

function branchSummary(): { sidebar: string; deck: string; topbar: string; topbarHidden: boolean } {
  const repos = state.discoveredRepos;
  if (repos.length > 1) {
    const countLabel = t("repos.count", { count: repos.length });
    const selected = state.selectedRepoPath
      ? repos.find((repo) => repo.path === state.selectedRepoPath)
      : repos.find((repo) => repo.is_root);
    if (selected) {
      const branch = selected.branch || state.branch || "main";
      return {
        sidebar: `${countLabel} ▾`,
        deck: `${countLabel} ▾`,
        topbar: `${selected.name} · ${branch}`,
        topbarHidden: false,
      };
    }
    return {
      sidebar: `${countLabel} ▾`,
      deck: `${countLabel} ▾`,
      topbar: countLabel,
      topbarHidden: false,
    };
  }
  if (repos.length === 0 && state.branch === "not a git repo") {
    const noneLabel = t("repos.none");
    return { sidebar: noneLabel, deck: noneLabel, topbar: "", topbarHidden: true };
  }
  const branch = state.branch || "main";
  return { sidebar: branch, deck: branch, topbar: branch, topbarHidden: false };
}

function renderInChatSwarmCard(): string {
  const swarm = state.swarm as { status?: string; goal?: string; id?: string; agents?: Array<{ id?: string; role?: string; state?: string; ok?: boolean }> } | null;
  const agents = Array.isArray(swarm?.agents) ? swarm!.agents! : [];
  if (!swarm || agents.length === 0) return "";
  const status = String(swarm.status ?? "running");
  const rows = agents.slice(0, 8).map((agent) => {
    const failed = agent.ok === false;
    const ready = agent.state === "completed" && agent.ok !== false;
    const dot = failed ? "failed" : ready ? "ready" : "running";
    const label = escapeHtml(String(agent.role ?? agent.id ?? "agent"));
    const stateLabel = escapeHtml(String(agent.state ?? (failed ? "failed" : "running")));
    return `<span class="in-chat-swarm-agent"><span class="in-chat-swarm-dot ${dot}" aria-hidden="true"></span><span>${label}</span><small>${stateLabel}</small></span>`;
  }).join("");
  return `<details class="in-chat-swarm-card" id="in-chat-swarm-card" ${status === "running" ? "open" : ""}>
    <summary class="in-chat-swarm-head">
      <span>Swarm · ${escapeHtml(status)} · ${agents.length} agent${agents.length === 1 ? "" : "s"}</span>
      <button type="button" class="ghost-button small" data-action="open-swarm-inspector">Inspect</button>
    </summary>
    <div class="in-chat-swarm-agents">${rows}</div>
  </details>`;
}

let chatScrollPinned = true;
let chatListenersBound = false;
let lastChatSession: string | null | undefined = undefined;

/**
 * Bind chat scroll anchoring and native `<details>` disclosure persistence.
 * Disclosure state lives in the exported Sets in `chat.ts`; the DOM only
 * reflects it, so streaming updates can never collapse an open tool group.
 */
function ensureChatListeners(chat: HTMLElement): void {
  if (chatListenersBound) return;
  chatListenersBound = true;
  chat.addEventListener("scroll", () => {
    const distance = chat.scrollHeight - chat.scrollTop - chat.clientHeight;
    chatScrollPinned = distance <= 40;
  }, { passive: true });
  // `toggle` does not bubble, so capture it at the container.
  chat.addEventListener("toggle", (event) => {
    const target = event.target as HTMLElement | null;
    if (!target || target.tagName !== "DETAILS") return;
    const open = (target as HTMLDetailsElement).open || target.hasAttribute("open");
    const groupKey = target.dataset?.toolGroupKey;
    if (groupKey) setToolGroupOpen(groupKey, open);
    const cardKey = target.dataset?.toolCardKey;
    if (cardKey) setToolCardOpen(cardKey, open);
  }, true);
}

function messageRenderSignature(message: MessageView): string {
  const images = (message.images ?? []).map((image) => {
    const payload = image.dataBase64 ?? image.src ?? "";
    return [
      image.name ?? "",
      image.mimeType ?? "",
      image.width ?? 0,
      image.height ?? 0,
      payload.length,
      payload.slice(0, 24),
      payload.slice(-24),
    ];
  });
  return JSON.stringify([
    message.role,
    message.text,
    message.reasoning ?? "",
    message.model ?? "",
    message.usage ?? "",
    message.streaming ?? false,
    images,
    message.tools.map((tool) => [
      tool.callId,
      tool.tool,
      tool.target,
      tool.ok ?? null,
      tool.output,
    ]),
    state.locale,
  ]);
}

interface DesiredChatNode {
  key: string;
  signature: string;
  build: () => HTMLElement;
}

function reconcileChatInner(inner: HTMLElement, desired: DesiredChatNode[]): void {
  const existing = new Map<string, HTMLElement>();
  for (const child of Array.from(inner.children) as HTMLElement[]) {
    const key = child.dataset.renderKey;
    if (key) existing.set(key, child);
  }
  const desiredByKey = new Map(desired.map((entry) => [entry.key, entry]));
  for (const [key, node] of existing) {
    const entry = desiredByKey.get(key);
    if (!entry || node.dataset.renderSignature !== entry.signature) {
      node.remove();
      existing.delete(key);
    }
  }
  const finalNodes: HTMLElement[] = [];
  for (const entry of desired) {
    let node = existing.get(entry.key);
    if (!node || !node.isConnected || node.dataset.renderSignature !== entry.signature) {
      node = entry.build();
      node.dataset.renderKey = entry.key;
      node.dataset.renderSignature = entry.signature;
    }
    finalNodes.push(node);
  }
  for (let index = 0; index < finalNodes.length; index += 1) {
    const node = finalNodes[index]!;
    const current = inner.children[index] ?? null;
    if (node !== current) inner.insertBefore(node, current);
  }
  while (inner.children.length > finalNodes.length) {
    inner.lastElementChild?.remove();
  }
}

function firstVisibleChatAnchor(chat: HTMLElement, inner: HTMLElement): { key: string; offset: number } | null {
  const chatTop = chat.getBoundingClientRect().top;
  for (const child of Array.from(inner.children) as HTMLElement[]) {
    const key = child.dataset.renderKey;
    if (!key) continue;
    const rect = child.getBoundingClientRect();
    if (rect.bottom > chatTop + 1) {
      return { key, offset: rect.top - chatTop };
    }
  }
  return null;
}

function renderVerticalChrome(): void {
  const pack = state.activeVertical as any;
  const badge = q("#vertical-badge");
  if (badge) {
    if (pack && pack.display_name) {
      badge.hidden = false;
      badge.textContent = `◆ ${String(pack.display_name)}`;
      badge.title = String(pack.tagline ?? pack.display_name);
      badge.dataset.verticalId = String(pack.id ?? "");
      badge.dataset.verticalMode = String((state.activeVerticalMode as any)?.id ?? "");
    } else {
      badge.hidden = true;
      badge.textContent = "";
      delete badge.dataset.verticalId;
      delete badge.dataset.verticalMode;
    }
  }
  const statusPills = q("#vertical-status-pills");
  if (statusPills) {
    const html = pack && (pack.id || pack.plugin)
      ? renderStatusPillsMarkup(state.verticalStatusPills, state.verticalStatusPillsError)
      : "";
    statusPills.hidden = !html;
    setHtmlIfChanged(statusPills, html);
  }
  const topbarPanels = q("#vertical-topbar-panels");
  if (topbarPanels) {
    const html = renderPanelSlot("topbar_badge");
    topbarPanels.hidden = !html;
    setHtmlIfChanged(topbarPanels, html);
  }
  const sidebar = q("#vertical-sidebar");
  if (sidebar) {
    const html = renderPanelSlot("sidebar");
    sidebar.hidden = !html;
    setHtmlIfChanged(sidebar, html);
  }
  const workbench = q("#vertical-workbench");
  if (workbench) {
    const html = renderPanelSlot("workbench_tab");
    workbench.hidden = !html;
    setHtmlIfChanged(workbench, html);
  }
}

export function renderChat(): void {
  const chat = $("#chat");
  ensureChatListeners(chat);
  if (lastChatSession !== state.session) {
    lastChatSession = state.session;
    chatScrollPinned = true;
    resetChatViewState();
  }
  const summary = branchSummary();
  for (const msg of state.messages) {
    if (msg.role !== "assistant") continue;
    if (state.artifacts.length === 0 || extractedText.get(msg) !== msg.text) {
      try { extractArtifactsFromMarkdown(msg.text); } catch { /* keep chat rendering resilient */ }
      extractedText.set(msg, msg.text);
    }
  }
  const artifactsPill = q("#artifacts-pill");
  if (artifactsPill) artifactsPill.hidden = state.artifacts.length === 0;
  if (state.messages.length === 0) {
    chatScrollPinned = true;
    const welcomeEl = chat.querySelector<HTMLElement>(".welcome");
    const existingKicker = welcomeEl?.querySelector<HTMLElement>(".welcome-kicker");
    if (welcomeEl && existingKicker && welcomeEl.dataset.locale === state.locale) {
      existingKicker.textContent = `${summary.sidebar} · ${workspaceName(state.cwd)} · ${state.permissionMode}`;
    } else {
      chat.innerHTML = renderWelcomeMarkup(state);
      const rendered = chat.querySelector<HTMLElement>(".welcome");
      if (rendered) rendered.dataset.locale = state.locale;
    }
  } else {
    let inner = chat.querySelector<HTMLElement>(".chat-inner");
    if (!inner) {
      inner = document.createElement("div");
      inner.className = "chat-inner";
      chat.replaceChildren(inner);
    }
    const wasPinned = chatScrollPinned;
    const anchor = wasPinned ? null : firstVisibleChatAnchor(chat, inner);
    const desired: DesiredChatNode[] = [];
    const swarmCard = renderInChatSwarmCard();
    if (swarmCard) {
      desired.push({
        key: "swarm",
        signature: swarmCard,
        build: () => {
          const template = document.createElement("template");
          template.innerHTML = swarmCard.trim();
          return (template.content.firstElementChild as HTMLElement | null) ?? document.createElement("div");
        },
      });
    }
    state.messages.forEach((message, index) => {
      const key = `message:${index}`;
      const signature = messageRenderSignature(message);
      desired.push({
        key,
        signature,
        build: () => renderMessageElement(message, key),
      });
    });
    if (state.pending) {
      desired.push({
        key: "busy",
        signature: `busy:${state.locale}`,
        build: () => renderBusyRow(),
      });
    }
    reconcileChatInner(inner, desired);
    if (wasPinned) {
      // Same-frame follow: direct scrollTop assignment avoids CSS smooth lag.
      chat.scrollTop = chat.scrollHeight;
    } else if (anchor) {
      const anchorEl = Array.from(inner.children).find(
        (child) => (child as HTMLElement).dataset.renderKey === anchor.key,
      ) as HTMLElement | undefined;
      if (anchorEl) {
        const newOffset = anchorEl.getBoundingClientRect().top - chat.getBoundingClientRect().top;
        chat.scrollTop += newOffset - anchor.offset;
      }
    }
  }
  const titleEl = $("#session-title");
  titleEl.textContent = sessionDisplayTitle(state.title, state.cwd, t("chrome.newSessionLower"));
  titleEl.title = state.session ? t("session.renameHint") : "";
  const sessionLabel = $("#session-id");
  const ws = workspaceName(state.cwd).trim();
  // Never render a raw session UUID; keep the topbar human-readable and
  // localized in every locale (no English `session` leaking into TR mode).
  sessionLabel.textContent = state.session
    ? (ws ? t("chrome.sessionLabel", { workspace: ws }) : t("chrome.sessionActive"))
    : t("chrome.draftNoSession");
  const statusEl = $("#session-status");
  const rawStatus = state.approval?.state === "pending" ? "awaiting approval" : state.pending ? "active" : humanStatus(state.sessionStatus);
  const statusText = state.approval?.state === "pending"
    ? t("chrome.awaitingApproval")
    : state.pending
      ? t("chrome.active")
      : rawStatus === "idle"
        ? t("chrome.idle")
        : rawStatus;
  statusEl.textContent = statusText;
  statusEl.className = `badge ${statusClass(rawStatus)}`;
  const verificationEl = q("#verification-status");
  if (verificationEl) {
    if (state.session) {
      const summary = (state.sessionSummary ?? {}) as Record<string, unknown>;
      const verification = normalizeVerificationStatus(
        state.verificationStatus ?? summary.verification_status ?? summary.verificationStatus,
      );
      const verificationText = verification === "passed"
        ? t("verification.passed")
        : verification === "failed"
          ? t("verification.failed")
          : t("verification.notChecked");
      verificationEl.hidden = false;
      verificationEl.textContent = verificationText;
      verificationEl.className = `badge ${statusClass(verification === "passed" ? "verified" : verification)}`;
      verificationEl.title = t("verification.label");
    } else {
      verificationEl.hidden = true;
    }
  }
  const send = $("#send") as HTMLButtonElement;
  send.disabled = false;
  send.textContent = state.pending ? "⏎" : "↑";
  send.title = state.pending ? t("status.queued") : t("composer.send");
  ($("#stop-button") as HTMLButtonElement).hidden = !state.pending;
  const perm = $("#permission-pill") as HTMLButtonElement;
  perm.textContent = modeLabel(state.permissionMode);
  perm.dataset.mode = state.permissionMode;
  const reasoning = $("#reasoning-pill") as HTMLButtonElement;
  reasoning.textContent = `${t("model.effort").toLowerCase()} · ${t(`model.effort.${state.reasoning}`).toLowerCase()}`;
  reasoning.title = `${t("reasoning.title")} · ${state.reasoning}`;
  reasoning.setAttribute("aria-label", `${t("reasoning.title")}: ${t(`model.effort.${state.reasoning}`)}`);
  const branchEl = q("#branch");
  if (branchEl) branchEl.textContent = summary.sidebar;
  const deckBranch = q("#deck-branch-name");
  if (deckBranch) deckBranch.textContent = summary.deck;
  const topbarBranch = q("#topbar-branch");
  if (topbarBranch) { topbarBranch.textContent = summary.topbar; topbarBranch.hidden = summary.topbarHidden; }
  const deckWorkspace = q("#deck-workspace-name");
  if (deckWorkspace) deckWorkspace.textContent = workspaceName(state.cwd) || t("chrome.workspace");
  const workspaceNameEl = q("#workspace-name");
  if (workspaceNameEl) workspaceNameEl.textContent = state.cwd ? workspaceName(state.cwd) : t("sidebar.chooseFolder");
  const workspacePathEl = q("#workspace-path");
  if (workspacePathEl) workspacePathEl.textContent = state.cwd ? displayWorkspacePath(state.cwd) : "";
  updateEnvironmentLabels();
  const prompt = q<HTMLTextAreaElement>("#prompt");
  if (prompt) prompt.placeholder = composerPlaceholder();
  $("#approval-indicator").hidden = state.approval?.state !== "pending";
  renderUpdatePill();
  renderModelButton();
  const attHtml = renderAttachmentsMarkup(state);
  const attEl = $("#attachments");
  attEl.hidden = !attHtml;
  setHtmlIfChanged(attEl, attHtml);
  const queueHtml = renderQueueMarkup(state);
  const queueEl = $("#queue-slot");
  queueEl.hidden = !queueHtml;
  setHtmlIfChanged(queueEl, queueHtml);
  setHtmlIfChanged(q("#approval-slot"), approvalMarkup(state.approval, state.approvalInspect));
  setHtmlIfChanged(q("#project-tree"), projectTreeMarkup(state, collapsedProjects));
  const activity = activityForState();
  state.activity = activity;
  document.body.classList.toggle("light", resolvedTheme() === "light");
  setActivity(activity);
  setMascotExpression(activity);
  if (state.pending) {
    const phase = state.messages.at(-1)?.tools.find((tool) => tool.ok === undefined)?.tool ?? "thinking";
    const tokens = state.messages.reduce((sum, m) => sum + Number(m.usage?.match(/(\d+) out/)?.[1] ?? 0), 0);
    updateWorking(phase, tokens);
    if (($("#working-bar") as HTMLElement).hidden) startWorking(phase, tokens);
  } else stopWorking();
  if (document.querySelector("#welcome-wordmark")) refreshWordmark();
  renderArtifactsDrawer();
  renderVerticalChrome();
}

export function renderSidePanel(): void {
  const activeTab =
    state.sideTab === "automations"
      ? "schedules"
      : state.sideTab === "chat"
        ? "sessions"
        : state.sideTab;
  for (const btn of document.querySelectorAll<HTMLButtonElement>("#side-tabs button")) {
    if (!btn.dataset.tab) continue;
    const active = btn.dataset.tab === activeTab;
    btn.classList.toggle("active", active);
    btn.setAttribute("aria-selected", String(active));
  }
  const panel = q("#side-panel");
  if (!panel) return;
  // Main navigation is handled by #main-views; keep the legacy panel hidden.
  panel.innerHTML = "";
  panel.hidden = true;
}
