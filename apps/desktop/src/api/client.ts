// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Typed daemon & Tauri transport client with automatic loopback HTTP fallback.

import { invoke } from "@tauri-apps/api/core";
import { commands } from "../bindings";
import type { Json } from "../lib/format";
import type { Result } from "../state/types";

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
    throw new Error(typeof result.error === "string" ? result.error : JSON.stringify(result.error));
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
    throw new Error(text || `${method} ${normalized} -> HTTP ${response.status}`);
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
  try {
    return await invoke<string>("clone_repo", { url, parent, name });
  } catch (error) {
    if (error instanceof Error) throw error;
    return unwrap(await commands.cloneRepo(url, parent, name));
  }
}

/** Create a git worktree through the validated Tauri bridge (desktop only). */
export async function createWorktreeDesktop(repository: string, branch: string, path: string): Promise<string> {
  if (!isTauri()) throw new Error("desktop bridge unavailable");
  return invoke<string>("create_worktree_at", { repository, branch, path });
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
      await invoke<string>("open_external_url", { url: raw });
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
    version: "1.0.2",
  };
}

export async function selectWorkspace(path: string): Promise<Json> {
  if (isTauri()) {
    return JSON.parse(unwrap(await commands.setWorkspace(path))) as Json;
  }
  return { cwd: path, branch: "main" };
}

export async function spawnShell(): Promise<void> {
  if (isTauri()) {
    unwrap(await commands.spawnShell());
  }
}

export async function writeShell(data: string): Promise<void> {
  if (isTauri()) {
    await commands.writeShell(data);
  }
}

export async function fetchDaemonLogTail(lines = 200): Promise<string> {
  if (isTauri()) {
    return unwrap(await commands.daemonLogTail(lines));
  }
  const telemetry = await httpJson<Json>("GET", "/api/v1/telemetry/summary");
  return JSON.stringify(telemetry, null, 2);
}

export async function addCustomProviderTauri(params: {
  id: string;
  baseUrl: string;
  apiKeyEnv: string;
  models: string;
  apiKey: string;
  wire: string;
}): Promise<string> {
  if (isTauri()) {
    return unwrap(
      await commands.addCustomProvider(
        params.id,
        params.baseUrl,
        params.apiKeyEnv,
        params.models,
        params.apiKey,
        params.wire,
      ),
    );
  }
  await apiPost("/api/v1/providers/manage", {
    id: params.id,
    base_url: params.baseUrl,
    api_key_env: params.apiKeyEnv || null,
    wire: params.wire || "openai_chat",
    chat_models: params.models
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean),
    keys: params.apiKey
      ? [{ id: "key-1", name: "primary", api_key: params.apiKey, enabled: true, priority: 1, weight: 1 }]
      : [],
  });
  return `Saved provider ${params.id}`;
}

export function openSseStream(
  path: string,
  onEvent: (payload: Json) => void,
  onError?: () => void,
): () => void {
  if (isTauri() && typeof EventSource === "undefined") {
    return () => {};
  }
  const url = `${daemonBaseUrl()}${path.startsWith("/") ? path : `/${path}`}`;
  try {
    const source = new EventSource(url);
    source.onmessage = (event) => {
      try {
        onEvent(JSON.parse(event.data) as Json);
      } catch {
        // Ignore keep-alive comments or malformed chunks.
      }
    };
    source.onerror = () => {
      if (onError) onError();
    };
    return () => source.close();
  } catch {
    return () => {};
  }
}
