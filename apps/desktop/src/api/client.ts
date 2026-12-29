// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Typed daemon & Tauri transport client with automatic loopback HTTP fallback.

import desktopPkg from "../../package.json";
import { Channel } from "@tauri-apps/api/core";
import { commands, type DaemonStreamEvent } from "../bindings";
import type { Json } from "../lib/format";
import type { Result } from "../state/types";

/** Structured daemon/bridge failure with a user-safe message and raw details. */
export class DaemonApiError extends Error {
  readonly code: string;
  readonly status: number;
  readonly details: string;
  readonly retryable: boolean;

  constructor(
    message: string,
    options: { code?: string; status?: number; details?: string; retryable?: boolean } = {},
  ) {
    super(message);
    this.name = "DaemonApiError";
    this.code = options.code ?? "";
    this.status = options.status ?? 0;
    this.details = options.details ?? "";
    this.retryable = Boolean(options.retryable);
  }
}

function parseErrorEnvelope(text: string): { message: string; code: string; retryable: boolean } | null {
  let candidate = text.trim();
  const prefixed = /^daemon HTTP \d+:\s*(\{[\s\S]*\})$/.exec(candidate);
  if (prefixed) candidate = prefixed[1]!;
  if (!candidate.startsWith("{")) return null;
  try {
    const parsed = JSON.parse(candidate) as Json;
    if (!parsed || typeof parsed !== "object") return null;
    return {
      message: String(parsed.message ?? parsed.error ?? "").trim(),
      code: String(parsed.code ?? "").trim(),
      retryable: Boolean(parsed.retryable),
    };
  } catch {
    return null;
  }
}

/** Parse a daemon JSON error body or Tauri bridge error into a clean failure. */
export function asDaemonError(error: unknown, status = 0, raw = ""): DaemonApiError {
  if (error instanceof DaemonApiError) return error;
  let message = "";
  let code = "";
  let retryable = false;
  let details = raw;
  if (typeof error === "string") {
    const text = error.trim();
    details = details || text;
    const envelope = parseErrorEnvelope(text);
    if (envelope) {
      message = envelope.message;
      code = envelope.code;
      retryable = envelope.retryable;
    } else {
      message = text;
    }
  } else if (error && typeof error === "object") {
    const value = error as Json;
    const text = typeof value.message === "string" ? value.message : "";
    const envelope = text ? parseErrorEnvelope(text) : null;
    if (envelope) {
      message = envelope.message || text;
      code = envelope.code;
      retryable = envelope.retryable;
      details = details || text;
    } else {
      message = String(value.message ?? value.error ?? "").trim();
      code = String(value.code ?? "").trim();
      retryable = Boolean(value.retryable);
      if (!details) {
        details = error instanceof Error
          ? (error.stack || error.message || String(error))
          : JSON.stringify(value);
      }
    }
  }
  if (!message) message = status ? `Request failed with HTTP ${status}` : "Request failed";
  return new DaemonApiError(message, { code, status, details, retryable });
}

/** User-facing summary plus expandable technical details for any thrown error. */
export function describeError(error: unknown): { message: string; details: string; code: string } {
  const daemon = asDaemonError(error, 0, "");
  return {
    message: daemon.message,
    details: daemon.details || daemon.message,
    code: daemon.code,
  };
}

declare global {
  interface Window {
    __FCODE_DAEMON_URL__?: string;
    __FCODE_DEFAULT_CWD__?: string;
  }
}

export function isTauri(): boolean {
  return "__TAURI_INTERNALS__" in window;
}

export function daemonBaseUrl(): string {
  const fromQuery = new URLSearchParams(window.location.search).get("daemon");
  if (fromQuery === "same-origin") return "";
  if (fromQuery !== null) return fromQuery.replace(/\/+$/, "");
  if (window.__FCODE_DAEMON_URL__ !== undefined) {
    return window.__FCODE_DAEMON_URL__.replace(/\/+$/, "");
  }
  return "http://127.0.0.1:8899";
}

export function unwrap<T>(result: Result<T>): T {
  if (result.status === "error") {
    throw asDaemonError(result.error);
  }
  return result.data;
}

async function httpJson<T = Json>(method: string, path: string, body?: unknown): Promise<T> {
  const normalized = path.startsWith("/") ? path : `/${path}`;
  const url = `${daemonBaseUrl()}${normalized}`;
  const response = await fetch(url, {
    method,
    headers: body !== undefined ? { "Content-Type": "application/json" } : undefined,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const text = await response.text();
  if (!response.ok) {
    throw asDaemonError(
      text || `${method} ${normalized} failed with HTTP ${response.status}`,
      response.status,
      text,
    );
  }
  if (!text.trim()) return {} as T;
  return JSON.parse(text) as T;
}

export async function daemonHealth(): Promise<string> {
  if (isTauri()) {
    return unwrap(await commands.daemonHealth());
  }
  const response = await fetch(`${daemonBaseUrl()}/healthz`);
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return (await response.text()) || "ok";
}

export async function apiGet<T = Json>(path: string): Promise<T> {
  if (isTauri()) {
    return JSON.parse(unwrap(await commands.daemonGet(path))) as T;
  }
  return httpJson<T>("GET", path);
}

export async function apiPost<T = Json>(path: string, body: unknown): Promise<T> {
  if (isTauri()) {
    return JSON.parse(unwrap(await commands.daemonPost(path, JSON.stringify(body)))) as T;
  }
  return httpJson<T>("POST", path, body);
}

export async function apiPatch<T = Json>(path: string, body: unknown): Promise<T> {
  if (isTauri()) {
    try {
      return JSON.parse(unwrap(await commands.daemonPatch(path, JSON.stringify(body)))) as T;
    } catch (error) {
      // Allow browser mock harnesses without daemon_patch to degrade cleanly.
      const msg = String(error);
      if (msg.includes("unknown command") || msg.includes("unsupported")) {
        return {} as T;
      }
      throw error;
    }
  }
  return httpJson<T>("PATCH", path, body);
}

export async function apiDelete<T = Json>(path: string): Promise<T> {
  if (isTauri()) {
    return JSON.parse(unwrap(await commands.daemonDelete(path))) as T;
  }
  return httpJson<T>("DELETE", path);
}

export async function apiPut<T = Json>(path: string, body: unknown): Promise<T> {
  if (isTauri()) {
    return JSON.parse(unwrap(await commands.daemonPost(path, JSON.stringify(body)))) as T;
  }
  return httpJson<T>("PUT", path, body);
}

export async function openConfigPath(kind: string, cwd?: string | null): Promise<string> {
  if (!isTauri()) return "";
  return unwrap(await commands.openConfigPath(kind, cwd ?? null));
}

export async function openProjectFolder(path: string): Promise<string> {
  if (!isTauri()) return "";
  return unwrap(await commands.openProjectFolder(path));
}

export async function openProjectTerminal(path: string): Promise<string> {
  if (!isTauri()) return "";
  return unwrap(await commands.openProjectTerminal(path));
}

export async function installStagedUpdate(path: string): Promise<string> {
  if (!isTauri()) return "";
  return unwrap(await commands.installStagedUpdate(path));
}

/** Clone a repository through the validated Tauri bridge (desktop only). */
export async function cloneRepoDesktop(url: string, parent: string, name: string): Promise<string> {
  if (!isTauri()) throw new Error("desktop bridge unavailable");
  return unwrap(await commands.cloneRepo(url, parent, name));
}

/** Create a git worktree through the validated Tauri bridge (desktop only). */
export async function createWorktreeDesktop(repository: string, branch: string, path: string): Promise<string> {
  if (!isTauri()) throw new Error("desktop bridge unavailable");
  return unwrap(await commands.createWorktreeAt(repository, branch, path));
}

/** Open validated external http(s) / mailto links with the host browser. */
export async function openExternalUrl(url: string): Promise<boolean> {
  const raw = String(url ?? "").trim();
  if (!raw) return false;
  try {
    const parsed = raw.toLowerCase().startsWith("mailto:")
      ? null
      : new URL(raw);
    if (parsed && parsed.protocol !== "http:" && parsed.protocol !== "https:") return false;
    if (!raw.toLowerCase().startsWith("mailto:") && !parsed) return false;
  } catch {
    return false;
  }
  if (isTauri()) {
    try {
      unwrap(await commands.openExternalUrl(raw));
      return true;
    } catch {
      return false;
    }
  }
  window.open(raw, "_blank", "noopener,noreferrer");
  return true;
}

export async function fetchWorkspaceInfo(): Promise<Json> {
  if (isTauri()) {
    return JSON.parse(unwrap(await commands.workspaceInfo())) as Json;
  }
  const fromQuery = new URLSearchParams(window.location.search).get("cwd");
  const cwd = fromQuery ?? window.__FCODE_DEFAULT_CWD__ ?? "";
  let branch = "main";
  try {
    const res = await httpJson<Json>("GET", `/api/v1/extensions?cwd=${encodeURIComponent(cwd)}`);
    if (typeof res.branch === "string" && res.branch) branch = res.branch;
  } catch {
    // Fallback cleanly when running against a fresh daemon.
  }
  return {
    cwd,
    branch,
    daemon: daemonBaseUrl(),
    version: desktopPkg.version,
  };
}

export async function selectWorkspace(path: string): Promise<Json> {
  if (isTauri()) {
    return JSON.parse(unwrap(await commands.setWorkspace(path))) as Json;
  }
  return { cwd: path, branch: "main" };
}

/** Current Tauri webview window label (falls back to `main` in browser mode). */
export function currentWindowLabel(): string {
  try {
    const internals = (window as unknown as {
      __TAURI_INTERNALS__?: {
        metadata?: {
          currentWindow?: { label?: string };
          currentWebview?: { label?: string };
        };
      };
    }).__TAURI_INTERNALS__;
    const label = internals?.metadata?.currentWindow?.label
      ?? internals?.metadata?.currentWebview?.label
      ?? "main";
    return typeof label === "string" && label.trim() ? label : "main";
  } catch {
    return "main";
  }
}

export async function spawnShell(): Promise<void> {
  if (isTauri()) {
    unwrap(await commands.spawnShell(currentWindowLabel()));
  }
}

export async function writeShell(data: string): Promise<void> {
  if (isTauri()) {
    await commands.writeShell(currentWindowLabel(), data);
  }
}

/** Spawn an independent desktop window attached to the same shared daemon. */
export async function openNewWindow(cwd?: string | null, sessionId?: string | null): Promise<string> {
  if (isTauri()) {
    return unwrap(await commands.openNewWindow(cwd ?? null, sessionId ?? null));
  }
  window.open(window.location.href, "_blank", "noopener");
  return "browser";
}

/** Read persisted restore state (`just_updated_from`, workspaces, session, locale, theme). */
export async function getRestoreState(): Promise<Json> {
  if (!isTauri()) {
    try {
      const previous = localStorage.getItem("fcode-just-updated-from");
      return previous ? { just_updated_from: previous } : {};
    } catch {
      return {};
    }
  }
  try {
    const raw = unwrap(await commands.getRestoreState());
    const parsed = JSON.parse(raw || "{}") as Json;
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    return {};
  }
}

export async function acknowledgeUpdateLaunch(): Promise<void> {
  try {
    localStorage.removeItem("fcode-just-updated-from");
  } catch {
    // ignore storage failures
  }
  if (!isTauri()) return;
  try {
    await commands.acknowledgeUpdateLaunch();
  } catch {
    // best effort
  }
}

/** Per-window launch route assigned by `open_new_window` (cwd / session). */
export async function getWindowContext(): Promise<{ cwd?: string | null; session_id?: string | null }> {
  if (!isTauri()) return {};
  try {
    const raw = unwrap(await commands.windowContext(currentWindowLabel()));
    const parsed = JSON.parse(raw || "{}") as { cwd?: string | null; session_id?: string | null };
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    return {};
  }
}

/** Persist restore state, stop the owned daemon, and apply the verified update. */
export async function applyUpdateAndRestart(
  path: string,
  restore: Json,
): Promise<{ ok: boolean; restarted: boolean; mode?: string; path?: string; message?: string }> {
  if (!isTauri()) {
    return { ok: true, restarted: false, mode: "browser", path, message: "" };
  }
  const raw = unwrap(await commands.applyUpdateAndRestart(path, JSON.stringify(restore)));
  return JSON.parse(raw) as { ok: boolean; restarted: boolean; mode?: string; path?: string; message?: string };
}

export async function fetchDaemonLogTail(lines = 200): Promise<string> {
  if (isTauri()) {
    return unwrap(await commands.daemonLogTail(lines));
  }
  const telemetry = await httpJson<Json>("GET", "/api/v1/telemetry/summary");
  return JSON.stringify(telemetry, null, 2);
}

/** Named SSE frames emitted by the daemon session stream. */
const NAMED_SSE_EVENTS = ["delta", "session", "lag", "error"] as const;

let sseStreamCounter = 0;

export function openSseStream(
  path: string,
  onEvent: (payload: Json) => void,
  onError?: () => void,
): () => void {
  if (isTauri()) {
    // The webview CSP forbids direct daemon HTTP; stream through the typed
    // Tauri channel bridge instead of EventSource. Unlike EventSource the
    // bridge does not survive the daemon closing the upstream connection, so
    // reconnect with backoff until the disposer runs. Without this, a idle
    // timeout or daemon restart would silently kill live deltas until the
    // next session switch.
    let closed = false;
    let attempt = 0;
    let retryTimer: ReturnType<typeof setTimeout> | null = null;
    let activeStreamId = "";
    const connect = (): void => {
      if (closed) return;
      const streamId = `sse-${Date.now()}-${++sseStreamCounter}`;
      activeStreamId = streamId;
      const channel = new Channel<DaemonStreamEvent>();
      channel.onmessage = (message) => {
        if (closed) return;
        attempt = 0;
        try {
          onEvent(JSON.parse(message.data) as Json);
        } catch {
          // Ignore keep-alive comments or malformed chunks.
        }
      };
      const reschedule = (): void => {
        if (closed || retryTimer !== null) return;
        // This stream id has finished; forget it so a later disposer does not
        // stop an id the registry already removed. Such stops would pile up
        // in the registry's pre-registration memory and eventually displace
        // stops that really do precede a new registration.
        if (activeStreamId === streamId) activeStreamId = "";
        const delay = Math.min(250 * 2 ** Math.min(attempt, 4), 5000);
        attempt += 1;
        retryTimer = setTimeout(() => {
          retryTimer = null;
          connect();
        }, delay);
        if (onError) onError();
      };
      void commands
        .daemonStream(path, streamId, channel)
        .then(() => {
          // Both a normal end-of-stream (daemon closed the response) and an
          // error need a reconnect; the durable journal replays from the new
          // connection.
          reschedule();
        })
        .catch(() => {
          reschedule();
        });
    };
    connect();
    return () => {
      if (closed) return;
      closed = true;
      if (retryTimer !== null) {
        clearTimeout(retryTimer);
        retryTimer = null;
      }
      if (activeStreamId) {
        void commands.daemonStreamStop(activeStreamId).catch(() => {});
      }
    };
  }
  const url = `${daemonBaseUrl()}${path.startsWith("/") ? path : `/${path}`}`;
  try {
    const source = new EventSource(url);
    const forward = (event: Event) => {
      const data = (event as MessageEvent).data;
      if (typeof data !== "string" || !data.trim()) return;
      try {
        onEvent(JSON.parse(data) as Json);
      } catch {
        // Ignore keep-alive comments or malformed chunks.
      }
    };
    source.onmessage = forward;
    for (const name of NAMED_SSE_EVENTS) {
      source.addEventListener(name, forward);
    }
    source.onerror = () => {
      if (onError) onError();
    };
    return () => source.close();
  } catch {
    return () => {};
  }
}
