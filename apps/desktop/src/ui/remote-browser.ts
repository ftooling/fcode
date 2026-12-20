// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Remote directory browser for WSL and SSH environments.
//!
//! Opens directly into the remote `$HOME` (the daemon expands an empty path to
//! `$HOME`), exposes clickable breadcrumbs, recent folders, live filtering and
//! path autocomplete, and supports keyboard navigation. Selecting a directory
//! hands a clean remote or `wsl://` path back to the caller so no raw
//! `\\?\UNC\...` prefix ever reaches the UI.

import { apiGet } from "../api/client";
import { closeModal, refreshModal, showModal } from "../components/modals";
import { t } from "../i18n";
import { displayWorkspacePath, escapeHtml, type Json } from "../lib/format";
import type { DiscoveredEnvironment } from "../state/types";

export interface RemoteBrowseEntry {
  name: string;
  path: string;
}

export interface RemoteBrowseResult {
  path: string;
  parent: string | null;
  entries: RemoteBrowseEntry[];
}

export interface RemoteBrowserOptions {
  initialPath?: string;
  onSelect: (path: string) => void | Promise<void>;
  onError?: (error: unknown) => void;
}

interface RemoteBrowserSession {
  env: DiscoveredEnvironment;
  options: RemoteBrowserOptions;
  path: string;
  parent: string | null;
  entries: RemoteBrowseEntry[];
  recent: string[];
  filter: string;
  activeIndex: number;
  loading: boolean;
  error: string;
  request: number;
  shown: boolean;
}

let activeBrowser: RemoteBrowserSession | null = null;
let browserListenerBound = false;

const RECENT_PREFIX = "fcode-remote-recents:";

/** Build the daemon browse URL for one environment/path pair. */
export function buildRemoteBrowseUrl(environmentId: string, path: string): string {
  return `/api/v1/environments/browse?env=${encodeURIComponent(environmentId)}&path=${encodeURIComponent(path ?? "")}`;
}

function trimTrailingSeparators(value: string): string {
  const trimmed = value.replace(/[\\/]+$/, "");
  return trimmed || value;
}

/** Parent directory of an absolute POSIX-style remote path. */
export function remoteParentPath(path: string): string | null {
  const clean = trimTrailingSeparators(String(path ?? ""));
  if (!clean || clean === "/") return null;
  if (/^[A-Za-z]:[\\/]?$/.test(clean)) return null;
  const index = Math.max(clean.lastIndexOf("/"), clean.lastIndexOf("\\"));
  if (index < 0) return null;
  if (index === 0) return "/";
  const parent = clean.slice(0, index);
  if (/^[A-Za-z]:$/.test(parent)) return `${parent}\\`;
  return parent;
}

function joinRemotePath(base: string, name: string): string {
  const root = trimTrailingSeparators(String(base ?? ""));
  const child = String(name ?? "").replace(/^[\\/]+/, "");
  if (!root) return child;
  if (!child) return root;
  return `${root}/${child}`;
}

function baseName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}

function normalizeEntry(raw: unknown, basePath: string): RemoteBrowseEntry | null {
  if (typeof raw === "string") {
    const value = raw.trim();
    if (!value || value === "." || value === "..") return null;
    const absolute = value.startsWith("/") || value.startsWith("\\") || /^[A-Za-z]:[\\/]/.test(value);
    const path = absolute ? value : joinRemotePath(basePath, value);
    return { name: baseName(value), path };
  }
  if (!raw || typeof raw !== "object") return null;
  const entry = raw as Json;
  const name = String(entry.name ?? entry.label ?? entry.file_name ?? "").trim();
  const rawPath = String(
    entry.path ??
      entry.full_path ??
      entry.absolute_path ??
      (name ? joinRemotePath(basePath, name) : ""),
  ).trim();
  if (!rawPath) return null;
  const kind = String(entry.kind ?? entry.type ?? "").toLowerCase();
  if (entry.is_dir === false || entry.is_directory === false || kind === "file") return null;
  return { name: name || baseName(rawPath), path: rawPath };
}

/**
 * Normalize the daemon's browse payload across the shapes older and newer
 * daemons may return (bare arrays, `entries`, `items`, `directories`).
 */
export function normalizeRemoteBrowseResponse(raw: unknown, requestedPath: string): RemoteBrowseResult {
  const object = raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Json) : {};
  const list = Array.isArray(raw)
    ? raw
    : [object.entries, object.items, object.directories, object.folders].find(Array.isArray) ?? [];
  const path = String(
    object.path ?? object.current ?? object.cwd ?? requestedPath ?? "",
  ).trim();
  const parentRaw = object.parent ?? object.parent_path;
  const parent = typeof parentRaw === "string"
    ? parentRaw
    : parentRaw === null
      ? null
      : remoteParentPath(path);
  const seen = new Set<string>();
  const entries = (list as unknown[])
    .map((item) => normalizeEntry(item, path))
    .filter((item): item is RemoteBrowseEntry => Boolean(item))
    .filter((item) => {
      if (seen.has(item.path)) return false;
      seen.add(item.path);
      return true;
    })
    .sort((left, right) => left.name.localeCompare(right.name));
  return { path, parent, entries };
}

/** Fetch one remote directory listing. */
export async function browseRemoteDirectory(
  environment: DiscoveredEnvironment | string,
  path: string,
): Promise<RemoteBrowseResult> {
  const environmentId = typeof environment === "string" ? environment : environment.id;
  const response = await apiGet<Json>(buildRemoteBrowseUrl(environmentId, path));
  return normalizeRemoteBrowseResponse(response, path);
}

function loadRecent(envId: string): string[] {
  try {
    const parsed = JSON.parse(localStorage.getItem(`${RECENT_PREFIX}${envId}`) ?? "[]");
    return Array.isArray(parsed)
      ? parsed.filter((item): item is string => typeof item === "string" && item.trim().length > 0).slice(0, 6)
      : [];
  } catch {
    return [];
  }
}

function rememberRecent(envId: string, path: string): string[] {
  const clean = String(path ?? "").trim();
  if (!clean) return loadRecent(envId);
  const next = [clean, ...loadRecent(envId).filter((item) => item !== clean)].slice(0, 6);
  try {
    localStorage.setItem(`${RECENT_PREFIX}${envId}`, JSON.stringify(next));
  } catch {
    // Storage may be unavailable in hardened contexts; keep the in-memory list.
  }
  return next;
}

/** Build clickable breadcrumb segments for an absolute POSIX path. */
export function remoteBreadcrumbs(path: string): Array<{ label: string; path: string }> {
  const clean = String(path ?? "").trim();
  if (!clean) return [];
  if (clean.startsWith("/")) {
    const segments = clean.split("/").filter(Boolean);
    const crumbs: Array<{ label: string; path: string }> = [{ label: "/", path: "/" }];
    let acc = "";
    for (const segment of segments) {
      acc += `/${segment}`;
      crumbs.push({ label: segment, path: acc });
    }
    return crumbs;
  }
  if (/^[A-Za-z]:[\\/]/.test(clean)) {
    const normalized = clean.replace(/\//g, "\\");
    const parts = normalized.split("\\").filter(Boolean);
    const crumbs: Array<{ label: string; path: string }> = [];
    let acc = "";
    parts.forEach((part, index) => {
      acc = index === 0 ? `${part}\\` : `${acc.replace(/\\$/, "")}\\${part}`;
      crumbs.push({ label: part, path: acc });
    });
    return crumbs;
  }
  return [{ label: clean, path: clean }];
}

function environmentTarget(env: DiscoveredEnvironment): string {
  if (env.kind === "wsl") return env.distro || env.name;
  if (env.kind === "ssh") return env.name || [env.user, env.host].filter(Boolean).join("@");
  return env.name;
}

function environmentKindLabel(env: DiscoveredEnvironment): string {
  if (env.kind === "wsl") return t("env.wsl");
  if (env.kind === "ssh") return t("env.ssh");
  return t("env.local");
}

function filteredEntries(session: RemoteBrowserSession): RemoteBrowseEntry[] {
  const query = session.filter.trim().toLowerCase();
  if (!query) return session.entries;
  return session.entries.filter((entry) => entry.name.toLowerCase().includes(query) || entry.path.toLowerCase().includes(query));
}

function renderBreadcrumbs(session: RemoteBrowserSession): string {
  const crumbs = remoteBreadcrumbs(displayWorkspacePath(session.path) || session.path);
  if (crumbs.length === 0) return "";
  return `<nav class="remote-browser-breadcrumbs" aria-label="${escapeHtml(t("remoteBrowser.breadcrumbs"))}">
    ${crumbs
      .map(
        (crumb, index) =>
          `<button type="button" class="remote-browser-crumb${index === crumbs.length - 1 ? " active" : ""}" data-rb-crumb="${escapeHtml(crumb.path)}" title="${escapeHtml(crumb.path)}"${index === crumbs.length - 1 ? ' aria-current="page"' : ""}>${escapeHtml(crumb.label)}</button>${index < crumbs.length - 1 ? `<span class="remote-browser-crumb-sep" aria-hidden="true">/</span>` : ""}`,
      )
      .join("")}
  </nav>`;
}

function renderRemoteBrowserMarkup(session: RemoteBrowserSession): string {
  const displayPath = displayWorkspacePath(session.path) || "/";
  const entries = filteredEntries(session);
  const hasFilter = session.filter.trim().length > 0;
  const suggestions = [...new Set([
    ...(session.parent ? [session.parent] : []),
    ...session.entries.map((entry) => entry.path),
    ...session.recent,
  ])];
  const list = session.loading
    ? `<div class="remote-browser-status">${escapeHtml(t("remoteBrowser.loading"))}</div>`
    : session.error
      ? `<div class="remote-browser-status error" role="alert">${escapeHtml(t("remoteBrowser.error", { error: session.error }))}</div>`
      : entries.length === 0
        ? `<div class="remote-browser-status">${escapeHtml(t(hasFilter ? "remoteBrowser.noMatches" : "remoteBrowser.empty"))}</div>`
        : entries
            .map(
              (entry, index) =>
                `<button type="button" class="remote-browser-entry${index === session.activeIndex ? " active" : ""}" data-rb-entry="${escapeHtml(entry.path)}" data-rb-index="${index}" title="${escapeHtml(entry.path)}" tabindex="${index === session.activeIndex ? "0" : "-1"}"><span class="remote-browser-entry-icon" aria-hidden="true">▸</span><span class="remote-browser-entry-name">${escapeHtml(entry.name)}</span></button>`,
            )
            .join("");
  const recent = session.recent.length > 0
    ? `<div class="remote-browser-recents"><span class="remote-browser-recents-label">${escapeHtml(t("remoteBrowser.recent"))}</span>${session.recent
        .map(
          (path) =>
            `<button type="button" class="remote-browser-recent" data-rb-recent="${escapeHtml(path)}" title="${escapeHtml(displayWorkspacePath(path))}">${escapeHtml(displayWorkspacePath(path))}</button>`,
        )
        .join("")}</div>`
    : "";
  const canSelect = !session.loading && !session.error && Boolean(session.path);
  return `<h2>${escapeHtml(t("remoteBrowser.title", { environment: `${environmentKindLabel(session.env)} · ${environmentTarget(session.env)}` }))}</h2>
    <p class="hint">${escapeHtml(t("remoteBrowser.hint"))}</p>
    <div id="remote-browser" class="remote-browser" data-env="${escapeHtml(session.env.id)}">
      <div class="remote-browser-bar">
        <button type="button" class="ghost-button small" data-rb-up ${session.parent ? "" : "disabled"}>↑ ${escapeHtml(t("remoteBrowser.up"))}</button>
        <button type="button" class="ghost-button small" data-rb-home ${session.path && session.path !== "/" ? "" : "disabled"}>⌂ ${escapeHtml(t("remoteBrowser.home"))}</button>
        <code class="remote-browser-path" title="${escapeHtml(displayPath)}">${escapeHtml(displayPath)}</code>
      </div>
      ${renderBreadcrumbs(session)}
      <form class="remote-browser-manual" data-rb-manual-form="1">
        <input data-rb-path-input list="rb-path-suggestions" value="${escapeHtml(session.path)}" placeholder="${escapeHtml(t("remoteBrowser.manual"))}" spellcheck="false" aria-label="${escapeHtml(t("remoteBrowser.manual"))}" />
        <button type="submit" class="ghost-button small">${escapeHtml(t("remoteBrowser.go"))}</button>
        <datalist id="rb-path-suggestions">${suggestions
          .map((path) => `<option value="${escapeHtml(path)}"></option>`)
          .join("")}</datalist>
      </form>
      <div class="remote-browser-filter-row">
        <input type="search" data-rb-filter value="${escapeHtml(session.filter)}" placeholder="${escapeHtml(t("remoteBrowser.filter"))}" spellcheck="false" aria-label="${escapeHtml(t("remoteBrowser.filter"))}" />
        <span class="hint remote-browser-keyboard-hint">${escapeHtml(t("remoteBrowser.keyboardHint"))}</span>
      </div>
      ${recent}
      <div class="remote-browser-list" role="group" aria-label="${escapeHtml(t("remoteBrowser.entries"))}">${list}</div>
      <div class="modal-actions">
        <button type="button" class="ghost-button" data-close-modal="1">${escapeHtml(t("common.cancel"))}</button>
        <button type="button" class="primary-button" data-rb-select ${canSelect ? "" : "disabled"}>${escapeHtml(t("remoteBrowser.open"))}</button>
      </div>
    </div>`;
}

function renderBrowser(): void {
  if (!activeBrowser) return;
  const markup = renderRemoteBrowserMarkup(activeBrowser);
  if (activeBrowser.shown) refreshModal(markup, true);
  else {
    showModal(markup, true);
    activeBrowser.shown = true;
  }
  bindBrowserKeydown();
}

function bindBrowserKeydown(): void {
  const browser = document.getElementById("remote-browser");
  if (!browser || browser.dataset.keydownBound === "1") return;
  browser.dataset.keydownBound = "1";
  browser.addEventListener("keydown", (event) => {
    const session = activeBrowser;
    if (!session) return;
    const options = [...browser.querySelectorAll<HTMLButtonElement>("[data-rb-entry]")];
    const active = document.activeElement as HTMLElement | null;
    const focusedEntry = active?.closest<HTMLElement>("[data-rb-entry]");
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (options.length === 0) return;
      event.preventDefault();
      event.stopPropagation();
      const currentIndex = focusedEntry
        ? Number(focusedEntry.dataset.rbIndex ?? 0)
        : session.activeIndex;
      const nextIndex = event.key === "ArrowDown"
        ? Math.min(options.length - 1, currentIndex + 1)
        : Math.max(0, currentIndex - 1);
      session.activeIndex = nextIndex;
      options[nextIndex]?.focus();
      options.forEach((option, index) => {
        option.classList.toggle("active", index === nextIndex);
        option.tabIndex = index === nextIndex ? 0 : -1;
      });
      return;
    }
    if (event.key === "Enter" && focusedEntry) {
      event.preventDefault();
      const path = focusedEntry.dataset.rbEntry ?? "";
      if (path) void navigateRemote(path);
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      activeBrowser = null;
      closeModal();
      return;
    }
    if (event.key === "Backspace" && !(active instanceof HTMLInputElement)) {
      if (session.parent) {
        event.preventDefault();
        void navigateRemote(session.parent);
      }
    }
  });
}

async function navigateRemote(path: string): Promise<void> {
  const session = activeBrowser;
  if (!session) return;
  session.loading = true;
  session.error = "";
  session.filter = "";
  session.activeIndex = 0;
  renderBrowser();
  const request = ++session.request;
  try {
    const result = await browseRemoteDirectory(session.env, path);
    if (activeBrowser !== session || session.request !== request) return;
    session.path = result.path;
    session.parent = result.parent;
    session.entries = result.entries;
    session.recent = rememberRecent(session.env.id, result.path);
  } catch (error) {
    if (activeBrowser !== session || session.request !== request) return;
    session.error = String(error);
  } finally {
    if (activeBrowser === session && session.request === request) {
      session.loading = false;
      renderBrowser();
    }
  }
}

function bindBrowserListener(): void {
  if (browserListenerBound || typeof document === "undefined") return;
  browserListenerBound = true;
  document.addEventListener("click", (event) => {
    const session = activeBrowser;
    if (!session) return;
    const target = event.target as HTMLElement | null;
    if (!target || typeof target.closest !== "function") return;
    if (target.closest("[data-close-modal]")) {
      activeBrowser = null;
      return;
    }
    const crumb = target.closest<HTMLElement>("[data-rb-crumb]");
    if (crumb) {
      const path = crumb.dataset.rbCrumb ?? "";
      if (path) void navigateRemote(path);
      return;
    }
    const recent = target.closest<HTMLElement>("[data-rb-recent]");
    if (recent) {
      const path = recent.dataset.rbRecent ?? "";
      if (path) void navigateRemote(path);
      return;
    }
    const entry = target.closest<HTMLElement>("[data-rb-entry]");
    if (entry) {
      const path = entry.dataset.rbEntry ?? entry.getAttribute("data-rb-entry") ?? "";
      if (path) void navigateRemote(path);
      return;
    }
    if (target.closest("[data-rb-up]")) {
      if (session.parent) void navigateRemote(session.parent);
      return;
    }
    if (target.closest("[data-rb-home]")) {
      void navigateRemote("");
      return;
    }
    if (target.closest("[data-rb-select]")) {
      if (session.loading || session.error || !session.path) return;
      const chosen = session.path;
      const options = session.options;
      activeBrowser = null;
      // Close the modal immediately; the caller's openWorkspace flow handles
      // path validation and any failure toast.
      closeModal();
      try {
        void Promise.resolve(options.onSelect(chosen)).catch((error) => {
          options.onError?.(error);
        });
      } catch (error) {
        options.onError?.(error);
      }
    }
  });
  document.addEventListener("submit", (event) => {
    const form = event.target as HTMLFormElement | null;
    if (!form || typeof form.hasAttribute !== "function" || !form.hasAttribute("data-rb-manual-form")) return;
    event.preventDefault();
    const input = form.querySelector<HTMLInputElement>("[data-rb-path-input]");
    const path = input?.value.trim() ?? "";
    void navigateRemote(path);
  });
  document.addEventListener("input", (event) => {
    const session = activeBrowser;
    if (!session) return;
    const target = event.target as HTMLInputElement | null;
    if (!target) return;
    if (target.matches?.("[data-rb-filter]")) {
      session.filter = target.value;
      session.activeIndex = 0;
      const selectionStart = target.selectionStart;
      renderBrowser();
      const next = document.querySelector<HTMLInputElement>("[data-rb-filter]");
      if (next) {
        next.focus({ preventScroll: true });
        try {
          if (selectionStart !== null) next.setSelectionRange(selectionStart, selectionStart);
        } catch {
          // ignore
        }
      }
    }
  });
  document.addEventListener("dblclick", (event) => {
    const session = activeBrowser;
    if (!session) return;
    const target = event.target as HTMLElement | null;
    const entry = target?.closest?.<HTMLElement>("[data-rb-entry]");
    if (!entry) return;
    event.preventDefault();
    const path = entry.dataset.rbEntry ?? "";
    if (path) void navigateRemote(path);
  });
}

/**
 * Open the remote folder browser modal for a WSL/SSH environment.
 *
 * The first request uses an empty path so the daemon resolves the remote
 * `$HOME` immediately; users never have to click Go to see their folders.
 */
export function openRemoteBrowserModal(
  env: DiscoveredEnvironment,
  options: RemoteBrowserOptions,
): void {
  activeBrowser = {
    env,
    options,
    path: options.initialPath ?? "",
    parent: null,
    entries: [],
    recent: loadRecent(env.id),
    filter: "",
    activeIndex: 0,
    loading: true,
    error: "",
    request: 0,
    shown: false,
  };
  bindBrowserListener();
  renderBrowser();
  void navigateRemote(activeBrowser.path);
}
