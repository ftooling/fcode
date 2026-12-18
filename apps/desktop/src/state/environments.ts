// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Workspace/environment path parsing and labels shared by the project tree,
//! environment picker, remote browser, and workspace opening flow.

import { t } from "../i18n";

export type WorkspaceEnvironmentKind = "local" | "wsl" | "ssh";

export interface ParsedWorkspaceEnvironment {
  kind: WorkspaceEnvironmentKind;
  isRemote: boolean;
  /** Stable daemon environment id (`local`, `wsl:<distro>`, `ssh:<alias>`). */
  envId: string;
  /** Distro name or SSH host alias. */
  name: string;
  /** Clean POSIX path for remote environments ("" for local). */
  posixPath: string;
  /** Original input path. */
  rawPath: string;
}

function posixFromTail(tail: string | undefined): string {
  const normalized = String(tail ?? "").replace(/\\/g, "/").replace(/^\/+/, "");
  return normalized ? `/${normalized}` : "/";
}

/** Parse `wsl://distro/path`, `ssh://alias/path`, WSL UNC paths, or local paths. */
export function parseWorkspaceEnvironment(raw: string): ParsedWorkspaceEnvironment {
  const value = String(raw ?? "").trim();
  const local: ParsedWorkspaceEnvironment = {
    kind: "local",
    isRemote: false,
    envId: "local",
    name: "",
    posixPath: "",
    rawPath: value,
  };
  if (!value) return local;
  let match = /^wsl:\/\/([^/\\]+)(?:[/\\](.*))?$/i.exec(value);
  if (match) {
    return {
      kind: "wsl",
      isRemote: true,
      envId: `wsl:${match[1]}`,
      name: match[1]!,
      posixPath: posixFromTail(match[2]),
      rawPath: value,
    };
  }
  match = /^wsl:([^/\\]+)$/i.exec(value);
  if (match) {
    return { kind: "wsl", isRemote: true, envId: `wsl:${match[1]}`, name: match[1]!, posixPath: "/", rawPath: value };
  }
  match = /^ssh:\/\/([^/\\]+)(?:[/\\](.*))?$/i.exec(value);
  if (match) {
    return {
      kind: "ssh",
      isRemote: true,
      envId: `ssh:${match[1]}`,
      name: match[1]!,
      posixPath: posixFromTail(match[2]),
      rawPath: value,
    };
  }
  match = /^ssh:([^/\\]+)$/i.exec(value);
  if (match) {
    return { kind: "ssh", isRemote: true, envId: `ssh:${match[1]}`, name: match[1]!, posixPath: "/", rawPath: value };
  }
  match = /^(?:\\\\\?\\)?UNC\\wsl(?:\$|\.localhost)\\([^\\]+)(?:\\(.*))?$/i.exec(value);
  if (match) {
    return {
      kind: "wsl",
      isRemote: true,
      envId: `wsl:${match[1]}`,
      name: match[1]!,
      posixPath: posixFromTail(match[2]),
      rawPath: value,
    };
  }
  match = /^\\\\wsl(?:\$|\.localhost)\\([^\\]+)(?:\\(.*))?$/i.exec(value);
  if (match) {
    return {
      kind: "wsl",
      isRemote: true,
      envId: `wsl:${match[1]}`,
      name: match[1]!,
      posixPath: posixFromTail(match[2]),
      rawPath: value,
    };
  }
  return local;
}

/** Convert a clean WSL POSIX path to the Windows UNC path the daemon/tools use. */
export function wslUncPath(distro: string, posixPath: string): string {
  const normalized = posixPath.replace(/\//g, "\\").replace(/^\\+/, "");
  return `\\\\wsl.localhost\\${distro}${normalized ? `\\${normalized}` : ""}`;
}

/** Stable environment id for a workspace path (`local`, `wsl:<distro>`, `ssh:<alias>`). */
export function workspaceEnvironmentId(path: string): string {
  return parseWorkspaceEnvironment(path).envId;
}

/** Short environment badge label used in the Projects list. */
export function workspaceEnvironmentBadge(path: string): string {
  const env = parseWorkspaceEnvironment(path);
  if (env.kind === "wsl") return `${t("env.wsl")} · ${env.name}`;
  if (env.kind === "ssh") return `${t("env.ssh")} · ${env.name}`;
  return t("env.local");
}

/** Resolve a remote browser selection against the active remote environment. */
export function remoteWorkspacePath(
  activeEnvId: string,
  activeEnvName: string,
  chosenPath: string,
  tauri: boolean,
): string {
  const value = String(chosenPath ?? "").trim();
  if (!value) return value;
  const parsed = parseWorkspaceEnvironment(value);
  if (parsed.isRemote) {
    if (parsed.kind === "wsl" && tauri) return wslUncPath(parsed.name, parsed.posixPath);
    return value;
  }
  const id = String(activeEnvId ?? "").trim();
  if (id.startsWith("wsl:")) {
    const distro = id.slice(4) || activeEnvName;
    const posix = value.startsWith("/") ? value : `/${value.replace(/\\/g, "/")}`;
    return tauri ? wslUncPath(distro, posix) : `wsl://${distro}${posix}`;
  }
  if (id.startsWith("ssh:")) {
    const alias = id.slice(4) || activeEnvName;
    const posix = value.startsWith("/") ? value : `/${value.replace(/\\/g, "/")}`;
    return `ssh://${alias}${posix}`;
  }
  return value;
}
