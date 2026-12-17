// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shell chrome: theme/locale application, workspace/model menus, chat,
//! left sidebar and the standalone artifacts drawer.

import { approvalMarkup } from "./approval";
import { refreshWordmark, setActivity } from "./brand";
import { renderBusyRow, renderMessageElement } from "./chat";
import { renderAttachmentsMarkup, renderQueueMarkup } from "./composer";
import { setMascotExpression } from "./mascot";
import { projectTreeMarkup } from "./project-tree";
import { applyTerminalTheme } from "./terminal";
import { renderWelcomeMarkup } from "./welcome";
import { startWorking, stopWorking, updateWorking } from "./working";
import { bindArtifactsPanelEvents, extractArtifactsFromMarkdown, renderArtifactsPanel } from "./artifacts-panel";
import { t } from "../i18n";
import { escapeHtml, humanStatus, statusClass, workspaceName } from "../lib/format";
import { activityForState, collapsedProjects, resolvedTheme, resolvedThemeId, state } from "../state/store";
import type { PermissionMode } from "../state/types";

let toastTimer = 0;
let inspectorReturnFocus: HTMLElement | null = null;
let drawerSignature = "";
const extractedText = new WeakMap<object, string>();

export function $<T extends HTMLElement = HTMLElement>(selector: string): T {
  const element = document.querySelector<T>(selector);
  if (!element) throw new Error(`missing element ${selector}`);
  return element;
}

function q<T extends HTMLElement = HTMLElement>(selector: string): T | null {
  return document.querySelector<T>(selector);
}

export function toast(message: string): void {
  const el = $("#toast");
  el.textContent = message;
  el.hidden = false;
  const live = q<HTMLElement>("#live-status");
  if (live) live.textContent = message;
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
}
export function applyLocaleToChrome(): void {
  document.documentElement.lang = state.locale;
  document.title = t("chrome.appTitle");
  const labels: Array<[string, string]> = [
    ["#side-tabs [data-tab='sessions']", t("nav.sessions")], ["#side-tabs [data-tab='schedules']", t("nav.automations")],
    ["#side-tabs [data-tab='mcp']", t("settings.tab.mcp")], ["#side-tabs [data-tab='plugins']", t("nav.pluginsSkills")],
    ["#side-tabs [data-tab='models']", t("settings.tab.models")], ["#side-tabs [data-tab='memory']", t("nav.memory")],
    ["#side-tabs [data-tab='settings']", t("nav.settings")], ["#side-tabs [data-action='search']", t("nav.search")],
    [".tree-header span", t("sidebar.projects")], ["#tree-open", t("sidebar.openFolder")],
    ["#terminal-button", t("terminal.title")], ["#terminal-close", t("common.close")], ["#attach-button", t("chrome.attachButton")],
    ["#stop-button", t("chrome.stopButton")], ["#approval-indicator", t("chrome.awaitingApproval")], ["#working-bar .working-hint", t("composer.escInterrupt")],
    ["#inspector-tabs [data-panel='swarm']", t("chrome.mission")], ["#inspector-tabs [data-panel='diff']", t("chrome.diff")], ["#inspector-tabs [data-panel='memory']", t("chrome.memory")],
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
  const wsName = document.querySelector<HTMLElement>("#workspace-name");
  if (wsName && !state.cwd) wsName.textContent = t("sidebar.chooseFolder");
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
  const envEl = document.querySelector<HTMLElement>("#environment");
  if (envEl) {
    envEl.textContent = state.daemonOnline
      ? navigator.userAgent.includes("Windows")
        ? t("sidebar.thisComputer")
        : t("sidebar.local")
      : t("sidebar.daemonOffline");
  }
  const envDeck = document.querySelector<HTMLElement>("#environment-deck");
  if (envDeck) envDeck.textContent = navigator.userAgent.includes("Windows") ? t("sidebar.thisComputer") : t("sidebar.local");
  const prompt = document.querySelector<HTMLTextAreaElement>("#prompt");
  if (prompt) prompt.placeholder = t("composer.placeholder", { name: workspaceName(state.cwd) || "fcode" });
  const hint = document.querySelector<HTMLElement>(".composer-hints .hint");
  if (hint) hint.textContent = t("composer.hintLine");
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
  $("#workspace-tabs").innerHTML = state.workspaces.slice(0, 4).map((e) =>
    `<button class="workspace-tab ${e.path === state.cwd ? "active" : ""}" data-workspace="${escapeHtml(e.path)}" title="${escapeHtml(e.path)}" aria-label="${escapeHtml(e.pinned ? `${e.name} (pinned)` : e.name)}">${escapeHtml(e.name)}</button>`,
  ).join("");
}
export function renderModelButton(): void {
  const model = state.model || t("chrome.chooseModel");
  const label = $("#model-button-label");
  label.textContent = model;
  label.dataset.modelLabel = model;
  const button = $("#model-button");
  button.title = `${model} · ${state.reasoning} · ${state.orchestratorMode}`;
  button.setAttribute("aria-label", `Model: ${model}. ${t("model.effort")}: ${state.reasoning}. ${t("model.orchestrator")}: ${state.orchestratorMode}.`);
}

const MODES: PermissionMode[] = ["ask", "plan", "auto-edit", "swarm-auto"];

export function renderModeMenu(): void {
  const menu = q("#mode-menu");
  if (!menu) return;
  menu.innerHTML = `<div class="popover-title">${escapeHtml(t("chrome.permissionTitle"))}</div>${MODES.map((mode) => {
    const active = state.permissionMode === mode;
    return `<button type="button" class="mode-option ${active ? "active" : ""}" data-mode-option="${mode}" data-mode="${mode}" role="menuitemradio" aria-checked="${active}"><span class="mode-option-copy"><strong>${escapeHtml(mode)}</strong><small>${escapeHtml(t(`mode.${mode}.desc`))}</small></span><span class="mode-option-mark" aria-hidden="true">${active ? "✓" : ""}</span></button>`;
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
    const selected = repos.find((repo) => repo.path === state.selectedRepoPath) ?? repos.find((repo) => repo.is_root) ?? repos[0];
    const branch = selected?.branch || state.branch || "main";
    return { sidebar: `${repos.length} git repos ▾`, deck: `${repos.length} git repos ▾`, topbar: `${selected?.name ?? t("repos.multiple")} · ${branch}`, topbarHidden: false };
  }
  if (repos.length === 0 && state.branch === "not a git repo") return { sidebar: "no git repo", deck: "no git repo", topbar: "", topbarHidden: true };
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

export function renderChat(): void {
  const chat = $("#chat");
  const nearBottom = chat.scrollHeight - chat.scrollTop - chat.clientHeight < 40;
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
    const inner = document.createElement("div");
    inner.className = "chat-inner";
    const swarmCard = renderInChatSwarmCard();
    if (swarmCard) inner.insertAdjacentHTML("beforeend", swarmCard);
    for (const msg of state.messages) inner.appendChild(renderMessageElement(msg));
    if (state.pending) inner.appendChild(renderBusyRow());
    chat.replaceChildren(inner);
  }
  if (nearBottom) chat.scrollTop = chat.scrollHeight;
  $("#session-title").textContent = !state.session && state.title === "new session" ? t("chrome.newSessionLower") : state.title;
  const sessionLabel = $("#session-id");
  const ws = workspaceName(state.cwd).trim();
  // Never render a raw session UUID; keep the topbar human-readable.
  sessionLabel.textContent = state.session ? (ws ? `session · ${ws}` : "session active") : t("chrome.draftNoSession");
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
  const send = $("#send") as HTMLButtonElement;
  send.disabled = false;
  send.textContent = state.pending ? "⏎" : "↑";
  send.title = state.pending ? t("status.queued") : t("composer.send");
  ($("#stop-button") as HTMLButtonElement).hidden = !state.pending;
  const perm = $("#permission-pill") as HTMLButtonElement;
  perm.textContent = state.permissionMode;
  perm.dataset.mode = state.permissionMode;
  const reasoning = $("#reasoning-pill") as HTMLButtonElement;
  reasoning.textContent = `${t("model.effort").toLowerCase()} · ${state.reasoning}`;
  const branchEl = q("#branch");
  if (branchEl) branchEl.textContent = summary.sidebar;
  const deckBranch = q("#deck-branch-name");
  if (deckBranch) deckBranch.textContent = summary.deck;
  const topbarBranch = q("#topbar-branch");
  if (topbarBranch) { topbarBranch.textContent = summary.topbar; topbarBranch.hidden = summary.topbarHidden; }
  $("#deck-workspace-name").textContent = workspaceName(state.cwd) || t("chrome.workspace");
  $("#environment-deck").textContent = navigator.userAgent.includes("Windows") ? t("sidebar.thisComputer") : t("sidebar.local");
  $("#approval-indicator").hidden = state.approval?.state !== "pending";
  renderModelButton();
  const attHtml = renderAttachmentsMarkup(state);
  const attEl = $("#attachments");
  attEl.hidden = !attHtml;
  attEl.innerHTML = attHtml;
  const queueHtml = renderQueueMarkup(state);
  const queueEl = $("#queue-slot");
  queueEl.hidden = !queueHtml;
  queueEl.innerHTML = queueHtml;
  $("#approval-slot").innerHTML = approvalMarkup(state.approval, state.approvalInspect);
  $("#project-tree").innerHTML = projectTreeMarkup(state, collapsedProjects);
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
}

export function renderSidePanel(): void {
  for (const btn of document.querySelectorAll<HTMLButtonElement>("#side-tabs button")) {
    const active = btn.dataset.tab === state.sideTab;
    btn.classList.toggle("active", active);
    btn.setAttribute("aria-selected", String(active));
  }
  const panel = q("#side-panel");
  if (!panel) return;
  // Main navigation is handled by #main-views; keep the legacy panel hidden.
  panel.innerHTML = "";
  panel.hidden = true;
}
