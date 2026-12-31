// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Session Info floating card: identity, environment, workspace, model,
//! token/cost accounting, elapsed time and clipboard actions.

import { t } from "../i18n";
import { displayWorkspacePath, escapeHtml, normalizeVerificationStatus, type Json } from "../lib/format";
import { state } from "../state/store";
import type { UiState, VerificationCheckView } from "../state/types";
import { closeFloatingSurface, openFloatingSurface } from "../ui/floating";
import { activeEnvironmentLabel } from "./shell-chrome";

export interface SessionInfoModel {
  hasSession: boolean;
  sessionId: string;
  title: string;
  environment: string;
  workspacePath: string;
  branch: string;
  provider: string;
  model: string;
  effort: string;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  estimatedCost: number;
  elapsed: string;
  verificationStatus: "not_checked" | "passed" | "failed";
  verificationChecks: VerificationCheckView[];
}

function parseVerificationChecks(raw: unknown): VerificationCheckView[] {
  if (!Array.isArray(raw)) return [];
  return raw.map((item) => {
    const check = (item ?? {}) as Json;
    return {
      name: String(check.name ?? "check"),
      program: String(check.program ?? ""),
      args: Array.isArray(check.args) ? check.args.map(String) : [],
      passed: Boolean(check.passed),
      exitCode: check.exit_code == null ? null : Number(check.exit_code),
      durationMs: Number(check.duration_ms ?? 0),
      timedOut: Boolean(check.timed_out),
      output: String(check.output ?? ""),
    };
  });
}

function verificationLabel(status: string): string {
  if (status === "passed") return t("verification.passed");
  if (status === "failed") return t("verification.failed");
  return t("verification.notChecked");
}

function firstPositive(...values: unknown[]): number {
  for (const value of values) {
    const parsed = Number(value);
    if (Number.isFinite(parsed) && parsed > 0) return parsed;
  }
  return 0;
}

function parseTimestamp(value: unknown): number | null {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (typeof value !== "string" || !value.trim()) return null;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : null;
}

/** Compact elapsed duration used by the Session Info card. */
export function formatElapsed(milliseconds: number): string {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${seconds % 60}s`;
  const hours = Math.floor(minutes / 60);
  return `${hours}h ${minutes % 60}m`;
}

function usageTotals(source: UiState): { input: number; output: number; cached: number } {
  let input = 0;
  let output = 0;
  let cached = 0;
  for (const event of source.events) {
    const kind = (event as Json)?.kind;
    if (kind?.type !== "assistant_message") continue;
    const usage = kind?.data?.usage;
    if (!usage) continue;
    input += firstPositive(usage.input_tokens);
    output += firstPositive(usage.output_tokens);
    cached += firstPositive(
      usage.cached_tokens,
      usage.cache_read_tokens,
      usage.cache_read_input_tokens,
    );
  }
  if (input > 0 || output > 0 || cached > 0) return { input, output, cached };

  // Older journals without structured usage still carry the compact
  // "<n> in · <m> out" string on each assistant message.
  for (const message of source.messages) {
    const match = /(\d+)\s+in\s*·\s*(\d+)\s+out/i.exec(message.usage ?? "");
    if (!match) continue;
    input += Number(match[1]);
    output += Number(match[2]);
  }
  return { input, output, cached };
}

/** Collect the display model for the Session Info card. */
export function collectSessionInfo(
  source: UiState,
  environmentLabel: string,
  now = Date.now(),
): SessionInfoModel {
  const summary = (source.sessionSummary ?? {}) as Json;
  const summaryUsage = (summary.usage ?? {}) as Json;
  const summaryInput = firstPositive(
    summary.input_tokens,
    summary.total_input_tokens,
    summaryUsage.input_tokens,
    summary.tokens?.input,
  );
  const summaryOutput = firstPositive(
    summary.output_tokens,
    summary.total_output_tokens,
    summaryUsage.output_tokens,
    summary.tokens?.output,
  );
  const summaryCached = firstPositive(
    summary.cached_tokens,
    summary.cache_read_tokens,
    summaryUsage.cached_tokens,
    summary.tokens?.cached,
  );
  const totals = source.sessionSpend &&
    (source.sessionSpend.input_tokens > 0 ||
      source.sessionSpend.output_tokens > 0 ||
      source.sessionSpend.cached_input_tokens > 0)
    ? {
        input: source.sessionSpend.input_tokens,
        output: source.sessionSpend.output_tokens,
        cached: source.sessionSpend.cached_input_tokens,
      }
    : summaryInput + summaryOutput + summaryCached > 0
      ? { input: summaryInput, output: summaryOutput, cached: summaryCached }
      : usageTotals(source);

  const model = source.model || String(summary.model ?? "") || "-";
  const provider = String(
    summary.provider ??
      summary.provider_id ??
      (model.includes("/") ? model.split("/")[0] : "-"),
  );
  const startedAt = parseTimestamp(
    summary.created_at ?? summary.started_at ?? summary.created,
  );
  const finishedAt = parseTimestamp(summary.updated_at ?? summary.finished_at);
  const terminal = source.sessionStatus === "ended" || source.sessionStatus === "failed";
  const end = terminal ? finishedAt : now;
  const elapsed = startedAt !== null && end !== null ? formatElapsed(end - startedAt) : "-";
  const verificationStatus = normalizeVerificationStatus(
    source.verificationStatus ?? summary.verification_status ?? summary.verificationStatus,
  );
  const rawChecks = Array.isArray(source.verificationChecks)
    ? source.verificationChecks
    : summary.verification_checks ?? summary.verificationChecks;
  const verificationChecks = parseVerificationChecks(rawChecks);

  return {
    hasSession: Boolean(source.session),
    sessionId: String(source.session ?? ""),
    title: String(source.title ?? ""),
    environment: environmentLabel,
    workspacePath: displayWorkspacePath(source.cwd) || "-",
    branch: source.branch || String(summary.branch ?? "") || "-",
    provider,
    model,
    effort: source.reasoning,
    inputTokens: totals.input,
    outputTokens: totals.output,
    cachedTokens: totals.cached,
    estimatedCost: firstPositive(
      source.sessionSpend?.estimated_cost_usd,
      summary.estimated_cost_usd,
      summary.total_estimated_cost_usd,
      summary.cost_usd,
    ),
    elapsed,
    verificationStatus,
    verificationChecks,
  };
}

function infoRow(label: string, value: string, suffix = ""): string {
  return `<div class="session-info-row"><span class="session-info-label">${escapeHtml(label)}</span><span class="session-info-value">${value}${suffix}</span></div>`;
}

/** Render the Session Info card markup from a collected model. */
export function renderSessionInfoMarkup(info: SessionInfoModel): string {
  const idRow = info.hasSession
    ? infoRow(
        t("sessionInfo.sessionId"),
        `<code class="session-info-id">${escapeHtml(info.sessionId)}</code>`,
        `<button type="button" class="ghost-button small" data-copy-session-id="${escapeHtml(info.sessionId)}">${escapeHtml(t("sessionInfo.copyId"))}</button>`,
      )
    : `<p class="hint">${escapeHtml(t("sessionInfo.noSession"))}</p>`;
  const resume = info.hasSession
    ? `<button type="button" class="ghost-button small" data-copy-resume="${escapeHtml(`fcode --resume ${info.sessionId}`)}">${escapeHtml(t("sessionInfo.copyResume"))}</button>`
    : "";
  const tokens = `${info.inputTokens} ${escapeHtml(t("sessionInfo.input"))} · ${info.outputTokens} ${escapeHtml(t("sessionInfo.output"))} · ${info.cachedTokens} ${escapeHtml(t("sessionInfo.cached"))}`;
  const verificationChecks = info.verificationChecks
    .map((check) => {
      const command = check.args.length
        ? `${check.program} ${check.args.join(" ")}`
        : check.program;
      const output = !check.passed && check.output.trim()
        ? `<pre class="session-info-output">${escapeHtml(check.output.trim().slice(0, 400))}</pre>`
        : "";
      return `<div class="session-info-check ${check.passed ? "ok" : "failed"}"><span>${check.passed ? "✓" : "✗"} ${escapeHtml(check.name)} · ${escapeHtml(command)} (${check.durationMs} ms)</span>${output}</div>`;
    })
    .join("");
  const verificationRow = `${infoRow(t("verification.label"), escapeHtml(verificationLabel(info.verificationStatus)))}${verificationChecks ? `<div class="session-info-checks">${verificationChecks}</div>` : ""}`;
  return `<div class="session-info-card" role="dialog" aria-label="${escapeHtml(t("sessionInfo.title"))}">
    <div class="session-info-head">
      <strong>${escapeHtml(t("sessionInfo.title"))}</strong>
      <button type="button" class="icon-button small" data-session-info-close="1" title="${escapeHtml(t("common.close"))}" aria-label="${escapeHtml(t("common.close"))}">×</button>
    </div>
    ${idRow}
    ${infoRow(t("sessionInfo.environment"), escapeHtml(info.environment))}
    ${infoRow(t("sessionInfo.workspace"), `<span title="${escapeHtml(info.workspacePath)}">${escapeHtml(info.workspacePath)}</span>`)}
    ${infoRow(t("sessionInfo.branch"), `<code>${escapeHtml(info.branch)}</code>`)}
    ${infoRow(t("sessionInfo.provider"), escapeHtml(info.provider))}
    ${infoRow(t("sessionInfo.model"), `<code>${escapeHtml(info.model)}</code>`, ` · ${escapeHtml(info.effort)}`)}
    ${verificationRow}
    ${infoRow(t("sessionInfo.tokens"), tokens)}
    ${infoRow(t("sessionInfo.cost"), `$${info.estimatedCost.toFixed(4)}`)}
    ${infoRow(t("sessionInfo.elapsed"), escapeHtml(info.elapsed))}
    <div class="session-info-actions">
      ${resume}
      <button type="button" class="ghost-button small" data-copy-details="1">${escapeHtml(t("sessionInfo.copyDetails"))}</button>
      <button type="button" class="ghost-button small" data-copy-transcript="1">${escapeHtml(t("sessionInfo.copyTranscript"))}</button>
    </div>
  </div>`;
}

/** Metadata lines shown in Session Info and copied by `/copy details`. */
export function buildSessionDetails(source: UiState = state): string[] {
  const info = collectSessionInfo(source, activeEnvironmentLabel(source));
  const lines: string[] = [];
  if (info.hasSession) lines.push(`Session: ${info.sessionId}`);
  lines.push(`Environment: ${info.environment}`);
  lines.push(`Workspace: ${info.workspacePath} (${info.branch})`);
  lines.push(`Provider: ${info.provider}`);
  lines.push(`Model: ${info.model} · ${info.effort}`);
  lines.push(`Verification: ${verificationLabel(info.verificationStatus)}`);
  for (const check of info.verificationChecks) {
    lines.push(`  ${check.passed ? "✓" : "✗"} ${check.name} (${check.durationMs} ms)`);
  }
  lines.push(`Tokens: ${info.inputTokens} in · ${info.outputTokens} out · ${info.cachedTokens} cached`);
  lines.push(`Est. cost: $${info.estimatedCost.toFixed(4)}`);
  lines.push(`Elapsed: ${info.elapsed}`);
  if (info.hasSession) lines.push(`Resume: fcode --resume ${info.sessionId}`);
  return lines;
}

export async function copySessionDetails(): Promise<boolean> {
  return copyText(buildSessionDetails().join("\n"));
}

/** Build a clean Markdown transcript for the current session. */
export function buildSessionTranscript(source: UiState = state): string {
  const info = collectSessionInfo(source, activeEnvironmentLabel(source));
  const lines: string[] = [`# ${info.title || t("chrome.newSessionLower")}`, ""];
  if (info.hasSession) lines.push(`- Session: \`${info.sessionId}\``);
  lines.push(`- Environment: ${info.environment}`);
  lines.push(`- Workspace: \`${info.workspacePath}\` (${info.branch})`);
  lines.push(`- Provider: ${info.provider}`);
  lines.push(`- Model: \`${info.model}\` · ${info.effort}`);
  lines.push(`- Verification: ${verificationLabel(info.verificationStatus)}`);
  for (const check of info.verificationChecks) {
    lines.push(`  - ${check.passed ? "passed" : "failed"}: \`${check.name}\` (${check.durationMs} ms)`);
  }
  lines.push(`- Tokens: ${info.inputTokens} in · ${info.outputTokens} out · ${info.cachedTokens} cached`);
  lines.push(`- Est. cost: $${info.estimatedCost.toFixed(4)}`);
  lines.push(`- Elapsed: ${info.elapsed}`);
  if (info.hasSession) lines.push(`- Resume: \`fcode --resume ${info.sessionId}\``);
  lines.push("");

  for (const message of source.messages) {
    const heading = message.role === "user"
      ? t("chat.roleYou")
      : message.role === "assistant"
        ? "fcode"
        : message.role === "system"
          ? t("chat.roleSystem")
          : t("status.error");
    lines.push(`## ${heading}`, "");
    if (message.text.trim()) lines.push(message.text.trim(), "");
    for (const tool of message.tools ?? []) {
      const status = tool.ok === undefined ? "running" : tool.ok ? "ok" : "error";
      lines.push(`- Tool \`${tool.tool}\` (\`${tool.target}\`): ${status}`);
      if (tool.output.trim()) {
        lines.push("", "```", tool.output.trim(), "```");
      }
      lines.push("");
    }
  }
  return `${lines.join("\n").trim()}\n`;
}

async function copyText(text: string): Promise<boolean> {
  try {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fall back to the textarea path below.
  }
  try {
    if (typeof document === "undefined") return false;
    const textarea = document.createElement("textarea");
    textarea.value = text;
    textarea.setAttribute("readonly", "");
    textarea.style.position = "fixed";
    textarea.style.opacity = "0";
    document.body.appendChild(textarea);
    textarea.select();
    const ok = document.execCommand("copy");
    textarea.remove();
    return ok;
  } catch {
    return false;
  }
}

function flashCopied(button: HTMLElement): void {
  const original = button.dataset?.label ?? button.textContent ?? "";
  if (button.dataset) button.dataset.label = original;
  button.textContent = t("chat.copied");
  setTimeout(() => {
    if (button.isConnected !== false) button.textContent = original;
  }, 1200);
}

export async function copySessionId(): Promise<boolean> {
  return state.session ? copyText(state.session) : false;
}

export async function copyResumeCommand(): Promise<boolean> {
  return state.session ? copyText(`fcode --resume ${state.session}`) : false;
}

export async function copySessionTranscript(): Promise<boolean> {
  return copyText(buildSessionTranscript());
}

function renderSessionInfo(): void {
  const surface = document.querySelector<HTMLElement>("#session-info");
  if (!surface) return;
  surface.innerHTML = renderSessionInfoMarkup(collectSessionInfo(state, activeEnvironmentLabel(state)));
}

function openSurface(anchor: HTMLElement, surface: HTMLElement): void {
  surface.hidden = false;
  anchor.setAttribute("aria-expanded", "true");
  openFloatingSurface({
    anchor,
    surface,
    placement: "bottom-start",
    margin: 8,
    onClose: () => anchor.setAttribute("aria-expanded", "false"),
  });
}

/** Open the Session Info card anchored to the topbar button. */
export function openSessionInfo(): void {
  const anchor = document.querySelector<HTMLElement>("#session-info-btn");
  const surface = document.querySelector<HTMLElement>("#session-info");
  if (!anchor || !surface) return;
  renderSessionInfo();
  if (surface.hidden) openSurface(anchor, surface);
}

/** Toggle the Session Info card from the topbar button. */
export function toggleSessionInfo(anchor: HTMLElement): void {
  const surface = document.querySelector<HTMLElement>("#session-info");
  if (!surface) return;
  if (!surface.hidden) {
    closeFloatingSurface(surface, false);
    anchor.setAttribute("aria-expanded", "false");
    return;
  }
  renderSessionInfo();
  openSurface(anchor, surface);
}

let interactionsBound = false;

/** Delegate clipboard actions inside the Session Info card (bound once). */
export function bindSessionInfoEvents(onNotify?: (message: string) => void): void {
  if (interactionsBound || typeof document === "undefined") return;
  const surface = document.querySelector<HTMLElement>("#session-info");
  if (!surface) return;
  interactionsBound = true;
  surface.addEventListener("click", (event) => {
    const target = event.target as HTMLElement | null;
    if (!target || typeof target.closest !== "function") return;
    if (target.closest("[data-session-info-close]")) {
      closeFloatingSurface(surface, true);
      return;
    }
    const idButton = target.closest<HTMLElement>("[data-copy-session-id]");
    if (idButton) {
      void copySessionId().then((ok) => {
        if (!ok) {
          onNotify?.(t("sessionInfo.copyFailed"));
          return;
        }
        flashCopied(idButton);
        onNotify?.(t("sessionInfo.copiedId"));
      });
      return;
    }
    const resumeButton = target.closest<HTMLElement>("[data-copy-resume]");
    if (resumeButton) {
      void copyResumeCommand().then((ok) => {
        if (!ok) {
          onNotify?.(t("sessionInfo.copyFailed"));
          return;
        }
        flashCopied(resumeButton);
        onNotify?.(t("sessionInfo.copiedResume"));
      });
      return;
    }
    const detailsButton = target.closest<HTMLElement>("[data-copy-details]");
    if (detailsButton) {
      void copySessionDetails().then((ok) => {
        if (!ok) {
          onNotify?.(t("sessionInfo.copyFailed"));
          return;
        }
        flashCopied(detailsButton);
        onNotify?.(t("sessionInfo.copiedDetails"));
      });
      return;
    }
    const transcriptButton = target.closest<HTMLElement>("[data-copy-transcript]");
    if (transcriptButton) {
      void copySessionTranscript().then((ok) => {
        if (!ok) {
          onNotify?.(t("sessionInfo.copyFailed"));
          return;
        }
        flashCopied(transcriptButton);
        onNotify?.(t("sessionInfo.copiedTranscript"));
      });
    }
  });
}
