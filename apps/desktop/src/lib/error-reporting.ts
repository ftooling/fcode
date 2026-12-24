// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Error classification for the contextual "Report on GitHub" surface.
//!
//! Core/internal failures get a scrubbed bug report button; expected user or
//! network failures (missing/invalid API key, rate limits, offline/DNS
//! timeouts, cancellation) never show a report affordance.

import { state } from "../state/store";

export interface ReportableErrorInput {
  code?: string | null;
  message?: string | null;
  details?: string | null;
  context?: string | null;
  status?: number | null;
}

export interface ErrorClassification {
  reportable: boolean;
  code: string;
  category: string;
}

function normalizedText(input: ReportableErrorInput): string {
  return [input.code, input.message, input.details, input.context]
    .filter((value) => typeof value === "string" && value.trim().length > 0)
    .join(" ")
    .toLowerCase();
}

function includesAny(text: string, needles: string[]): boolean {
  return needles.some((needle) => text.includes(needle));
}

/** Classify an error for report-button visibility. Fail closed to no button. */
export function classifyErrorForReport(input: ReportableErrorInput): ErrorClassification {
  const text = normalizedText(input);
  const status = typeof input.status === "number" ? input.status : 0;
  const context = String(input.context ?? "").toLowerCase();

  if (
    context === "window-error" ||
    context === "unhandled-rejection" ||
    includesAny(text, ["uncaught", "unhandled rejection", "unhandledrejection"])
  ) {
    return { reportable: true, code: "frontend_error", category: "frontend_error" };
  }
  if (
    includesAny(text, [
      "daemon offline",
      "daemon is offline",
      "daemon did not become healthy",
      "cannot connect to daemon",
      "cannot start fcode-daemon",
      "daemon_disconnect",
      "daemon_crash",
      "ipc listener failed",
      "ipc listener stopped",
    ])
  ) {
    return { reportable: true, code: "daemon_disconnect", category: "daemon_disconnect" };
  }
  if (
    includesAny(text, [
      "eventconflict",
      "event_conflict",
      "database is locked",
      "sqlite",
      "journal lock",
      "workspace_lock_busy",
      "lock conflict",
      "ipc conflict",
    ])
  ) {
    return { reportable: true, code: "journal_conflict", category: "journal_conflict" };
  }
  if (
    includesAny(text, [
      "invalid provider response",
      "provider_response_parse",
      "malformed sse",
      "sse body is not utf-8",
      "chat-completions json",
      "did not echo the requested model",
      "modelmismatch",
      "provider_model_mismatch",
      "unexpected provider response",
    ])
  ) {
    return { reportable: true, code: "provider_response_parse", category: "provider_response_parse" };
  }

  // Non-reportable user/network errors never surface a report button.
  if (
    status === 401 ||
    status === 403 ||
    includesAny(text, [
      "missing credential",
      "invalid api key",
      "invalid_api_key",
      "invalid api_key",
      "unauthorized",
      "authentication failed",
      "forbidden",
      "api key is invalid",
    ])
  ) {
    return { reportable: false, code: "auth", category: "auth" };
  }
  if (
    status === 429 ||
    includesAny(text, ["rate limit", "rate_limit", "too many requests", "quota exceeded", "429"])
  ) {
    return { reportable: false, code: "rate_limit", category: "rate_limit" };
  }
  if (
    includesAny(text, [
      "cancelled",
      "canceled",
      "aborted",
      "user cancel",
      "cancel_turn",
      "interrupted by user",
    ])
  ) {
    return { reportable: false, code: "cancelled", category: "cancelled" };
  }
  if (
    includesAny(text, [
      "dns resolution failed",
      "enotfound",
      "network is unreachable",
      "provider connection failed",
      "provider transport failed",
      "provider request timed out",
      "provider response stream was interrupted",
      "error decoding response body",
      "timed out",
      "timeout",
      "offline",
      "fetch failed",
      "failed to fetch",
      "networkerror",
    ])
  ) {
    return { reportable: false, code: "network", category: "network" };
  }
  if (
    includesAny(text, [
      "update failed",
      "update restart failed",
      "update download failed",
      "sha256 mismatch",
      "checksum",
      "updater",
      "update-check",
      "installer",
      "relaunch",
    ])
  ) {
    return { reportable: true, code: "updater_error", category: "updater_error" };
  }
  return { reportable: false, code: "", category: "" };
}

export function isReportableError(input: ReportableErrorInput): boolean {
  return classifyErrorForReport(input).reportable;
}

function systemVersion(): string {
  const raw = String((state.systemInfo as { version?: unknown } | null)?.version ?? state.version ?? "");
  const trimmed = raw.trim().replace(/^v/i, "");
  return trimmed ? `v${trimmed}` : "v?";
}

function systemOs(): string {
  const info = state.systemInfo as { os?: unknown; arch?: unknown } | null;
  const os = String(info?.os ?? (typeof navigator !== "undefined" ? navigator.platform : "") ?? "unknown");
  const arch = String(info?.arch ?? "unknown");
  return `${os} / ${arch}`;
}

/** Build the scrubbed bug-report notes for a classified error. */
export function buildReportNotes(input: ReportableErrorInput, classification: ErrorClassification): string {
  const message = String(input.message ?? "").trim();
  const details = String(input.details ?? "").trim();
  const lines = [
    `Error code: ${classification.code || "unknown"}`,
    `Category: ${classification.category || "unknown"}`,
    `Version: ${systemVersion()}`,
    `OS: ${systemOs()}`,
    "",
    "Summary:",
    message || "No summary was provided.",
  ];
  if (details && details !== message) {
    lines.push("", "Details:", details.slice(0, 4000));
  }
  return lines.join("\n");
}

export function contextualReportTitle(classification: ErrorClassification): string {
  const code = classification.code || "error";
  return `Bug report: fcode ${systemVersion()} [${code}]`;
}
