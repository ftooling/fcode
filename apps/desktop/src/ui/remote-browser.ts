// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Remote directory browser for WSL and SSH environments.
//!
//! The modal calls `GET /api/v1/environments/browse?env=<id>&path=<path>` and
//! lets the user walk a remote tree before selecting a folder. Selecting a
//! directory hands the clean remote path back to the caller (usually
//! `openWorkspace`), so no raw `\\?\UNC\...` path ever reaches the UI.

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
  loading: boolean;
  error: string;
  request: number;
  shown: boolean;
}

let activeBrowser: RemoteBrowserSession | null = null;
let browserListenerBound = false;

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

function renderRemoteBrowserMarkup(session: RemoteBrowserSession): string {
  const displayPath = displayWorkspacePath(session.path) || "/";
  const list = session.loading
    ? `<div class="remote-browser-status">${escapeHtml(t("remoteBrowser.loading"))}</div>`
    : session.error
      ? `<div class="remote-browser-status error" role="alert">${escapeHtml(t("remoteBrowser.error", { error: session.error }))}</div>`
      : session.entries.length === 0
        ? `<div class="remote-browser-status">${escapeHtml(t("remoteBrowser.empty"))}</div>`
        : session.entries
            .map(
              (entry) =>
                `<button type="button" class="remote-browser-entry" data-rb-entry="${escapeHtml(entry.path)}"><span class="remote-browser-entry-icon" aria-hidden="true">▸</span><span class="remote-browser-entry-name">${escapeHtml(entry.name)}</span></button>`,
            )
            .join("");
  const canSelect = !session.loading && !session.error && Boolean(session.path);
  return `<h2>${escapeHtml(t("remoteBrowser.title", { environment: `${environmentKindLabel(session.env)} · ${environmentTarget(session.env)}` }))}</h2>
    <p class="hint">${escapeHtml(t("remoteBrowser.hint"))}</p>
    <div id="remote-browser" class="remote-browser" data-env="${escapeHtml(session.env.id)}">
      <div class="remote-browser-bar">
        <button type="button" class="ghost-button small" data-rb-up ${session.parent ? "" : "disabled"}>↑ ${escapeHtml(t("remoteBrowser.up"))}</button>
        <code class="remote-browser-path" title="${escapeHtml(displayPath)}">${escapeHtml(displayPath)}</code>
      </div>
      <form class="remote-browser-manual" data-rb-manual-form="1">
        <input data-rb-path-input value="${escapeHtml(session.path)}" placeholder="${escapeHtml(t("remoteBrowser.manual"))}" spellcheck="false" aria-label="${escapeHtml(t("remoteBrowser.manual"))}" />
        <button type="submit" class="ghost-button small">${escapeHtml(t("remoteBrowser.go"))}</button>
      </form>
      <div class="remote-browser-list">${list}</div>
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
}

async function navigateRemote(path: string): Promise<void> {
  const session = activeBrowser;
  if (!session) return;
  session.loading = true;
  session.error = "";
  renderBrowser();
  const request = ++session.request;
  try {
    const result = await browseRemoteDirectory(session.env, path);
    if (activeBrowser !== session || session.request !== request) return;
    session.path = result.path;
    session.parent = result.parent;
    session.entries = result.entries;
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
    if (path) void navigateRemote(path);
  });
}

/**
 * Open the remote folder browser modal for a WSL/SSH environment.
 *
 * `onSelect` receives the clean remote path; callers usually forward it to
 * `openWorkspace`. The modal also supports manual path entry and graceful
 * errors when an older daemon does not expose the browse endpoint yet.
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
    loading: true,
    error: "",
    request: 0,
    shown: false,
  };
  bindBrowserListener();
  renderBrowser();
  void navigateRemote(activeBrowser.path);
}
