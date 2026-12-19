// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Pure formatting helpers shared by the desktop views.
//!
//! Markdown rendering (including `escapeHtml` / `inlineMarkdown`) lives in
//! `./markdown`; this module re-exports it so every existing
//! `from "../lib/format"` import keeps working unchanged.

import { escapeHtml, inlineMarkdown, renderMarkdown } from "./markdown";

export type Json = Record<string, any>;

export { escapeHtml, inlineMarkdown };

export function markdown(value: string): string {
  return renderMarkdown(value);
}

export function formatId(id: string | null | undefined): string {
  if (!id) return "no session";
  return id.slice(0, 13);
}

export function statusClass(status: string): string {
  if (["ready", "idle", "completed", "ok", "verified"].includes(status)) return "ready";
  if (["running", "active", "pending", "waiting", "awaiting_approval", "planning"].includes(status)) return "running";
  if (["failed", "ended", "cancelled", "error", "denied"].includes(status)) return "failed";
  return "";
}

export function workspaceName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.at(-1) ?? path;
}

const UNTITLED_SESSION_TITLES = new Set(["new session", "yeni oturum"]);
const RAW_UUID_SESSION_TITLE = /^[0-9a-f]{8}(?:-[0-9a-f]{1,12}){0,4}-?$/i;
const LEGACY_SESSION_PREFIX = /^desktop\s*·\s*/i;

/** Reduce a stored session title to a clean human title (empty when untitled). */
export function cleanSessionTitle(title: string | null | undefined): string {
  const cleaned = String(title ?? "").trim().replace(LEGACY_SESSION_PREFIX, "").trim();
  if (!cleaned || RAW_UUID_SESSION_TITLE.test(cleaned)) return "";
  if (UNTITLED_SESSION_TITLES.has(cleaned.toLowerCase())) return "";
  return cleaned;
}

/** Display title for session chrome; never shows the workspace name alone. */
export function sessionDisplayTitle(
  title: string | null | undefined,
  cwd = "",
  untitledLabel = "New session",
): string {
  const cleaned = cleanSessionTitle(title);
  const workspace = workspaceName(cwd).trim();
  if (!cleaned || (workspace && cleaned.toLowerCase() === workspace.toLowerCase())) {
    return untitledLabel;
  }
  return cleaned;
}

/**
 * Strip Windows extended-length prefixes from a workspace path for display.
 *
 * - `\\?\UNC\wsl.localhost\<distro>\...` (and `wsl$`) -> `wsl://<distro>/...`
 * - `\\?\C:\...` -> `C:\...`
 * - Plain `\\wsl.localhost\<distro>\...` -> `wsl://<distro>/...`
 *
 * Paths without a recognized extended/UNC-WSL prefix are returned unchanged
 * (trimmed), so short fallbacks never get mangled.
 */
export function cleanPathPrefix(raw: string): string {
  const value = String(raw ?? "").trim();
  if (!value) return value;

  const uncWsl = /^\\\\\?\\UNC\\([^\\]+)\\(.*)$/i.exec(value);
  if (uncWsl) {
    const server = uncWsl[1];
    const rest = uncWsl[2].replace(/\\/g, "/");
    if (/^(?:wsl\.localhost|wsl\$)$/i.test(server)) {
      const [distro, ...segments] = rest.split("/").filter(Boolean);
      if (distro) {
        return `wsl://${distro}${segments.length ? `/${segments.join("/")}` : ""}`;
      }
    }
    return `\\\\${server}\\${rest.replace(/\//g, "\\")}`;
  }

  const plainWsl = /^\\\\(?:wsl\.localhost|wsl\$)\\([^\\]+)(?:\\|$)(.*)$/i.exec(value);
  if (plainWsl) {
    const distro = plainWsl[1];
    const rest = plainWsl[2].replace(/\\/g, "/");
    return `wsl://${distro}${rest ? `/${rest}` : ""}`;
  }

  if (/^\\\\\?\\/.test(value)) return value.slice(4);
  return value;
}

/**
 * Human-friendly workspace path for every UI surface (`#workspace-path`,
 * switcher, tree tooltips, session info). Falls back to the cleaned value,
 * then to the raw input when cleaning yields an empty string.
 */
export function displayWorkspacePath(raw: string): string {
  const value = String(raw ?? "").trim();
  if (!value) return "";
  const cleaned = cleanPathPrefix(value);
  return cleaned || value;
}

export function modelWithEffort(route: string, effort: string): string {
  return route.includes("#") ? route : `${route}#${effort}`;
}

export function humanStatus(status: string): string {
  return status.replaceAll("_", " ");
}

export function relativeTime(timestamp: number | null | undefined): string {
  if (!timestamp) return "";
  const seconds = Math.max(0, Math.floor((Date.now() - timestamp) / 1000));
  if (seconds < 60) return `${Math.max(1, seconds)}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)}h`;
  return `${Math.floor(seconds / 86400)}d`;
}
