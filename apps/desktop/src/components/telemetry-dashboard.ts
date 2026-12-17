// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { getLocale, t } from "../i18n";
import { escapeHtml } from "../lib/format";
import type { UiState } from "../state/types";

const MIN = 'style="min-height:28px;"';

function num(value: any): number {
  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed : 0;
}

function fmt(value: number): string {
  return value.toLocaleString(getLocale() === "tr" ? "tr-TR" : "en-US");
}

function pairs(value: any): Array<[string, number]> {
  if (Array.isArray(value)) {
    return value.map((entry: any) => [
      String(entry?.name ?? entry?.model ?? entry?.key ?? entry?.operation ?? "unknown"),
      num(entry?.count ?? entry?.value ?? entry?.requests ?? entry?.tokens ?? 0),
    ]);
  }
  if (value && typeof value === "object") {
    return Object.keys(value).map((key) => [key, num(value[key])]);
  }
  return [];
}

function bars(entries: Array<[string, number]>): string {
  if (entries.length === 0) return `<p class="telemetry-empty">${escapeHtml(t("telemetry.noData"))}</p>`;
  const max = Math.max(1, ...entries.map((entry) => entry[1]));
  return entries
    .map(([label, value]) => {
      const width = Math.max(0, Math.min(100, (value / max) * 100));
      return `<div class="usage-bar-row">
        <span class="usage-bar-label">${escapeHtml(label)}</span>
        <div class="usage-bar-track"><div class="usage-bar-fill" style="width:${width}%"></div></div>
        <span class="usage-bar-value">${fmt(value)}</span>
      </div>`;
    })
    .join("");
}

export function renderTelemetryDashboardMarkup(state: UiState): string {
  const s = state as any;
  const summary = s.telemetry ?? s.telemetrySummary ?? {};
  const byModel = pairs(summary.by_model ?? summary.byModel);
  const byOperation = pairs(summary.by_operation ?? summary.byOperation);
  const operationOrder = ["chat", "tool", "swarm", "key_rotation"];
  const operationMap = new Map(byOperation);
  const operations: Array<[string, number]> = [
    ...operationOrder.map((op) => [op, operationMap.get(op) ?? 0] as [string, number]),
    ...byOperation.filter(([key]) => !operationOrder.includes(key)),
  ];

  const otlpEndpoint = escapeHtml(String(s.telemetryOtlpEndpoint ?? summary.otlp_endpoint ?? ""));
  const otlpEnabled = Boolean(s.telemetryEnabled ?? summary.telemetry_enabled);

  return `<div class="telemetry-dashboard">
    <div class="telemetry-cards">
      <div class="telemetry-card"><span>${escapeHtml(t("telemetry.requestsLabel"))}</span><strong>${fmt(num(summary.total_requests))}</strong></div>
      <div class="telemetry-card"><span>${escapeHtml(t("telemetry.tokensIn"))}</span><strong>${fmt(num(summary.total_input_tokens))}</strong></div>
      <div class="telemetry-card"><span>${escapeHtml(t("telemetry.tokensOut"))}</span><strong>${fmt(num(summary.total_output_tokens))}</strong></div>
      <div class="telemetry-card"><span>${escapeHtml(t("telemetry.errorsLabel"))}</span><strong>${fmt(num(summary.total_errors))}</strong></div>
      <div class="telemetry-card"><span>${escapeHtml(t("telemetry.avgLatency"))}</span><strong>${fmt(num(summary.avg_latency_ms))} ms</strong></div>
      <div class="telemetry-card"><span>${escapeHtml(t("telemetry.p95Latency"))}</span><strong>${fmt(num(summary.p95_latency_ms))} ms</strong></div>
    </div>
    <section class="telemetry-section">
      <h3>${escapeHtml(t("telemetry.byModel"))}</h3>
      <div class="usage-bars">${bars(byModel)}</div>
    </section>
    <section class="telemetry-section">
      <h3>${escapeHtml(t("telemetry.operations"))}</h3>
      <div class="operation-counts">
        ${operations
          .map(
            ([op, count]) =>
              `<div class="operation-count"><span>${escapeHtml(op)}</span><strong>${fmt(count)}</strong></div>`,
          )
          .join("")}
      </div>
    </section>
    <section class="telemetry-section">
      <h3>${escapeHtml(t("telemetry.exportSection"))}</h3>
      <div class="telemetry-actions">
        <button type="button" data-action="telemetry-export" ${MIN}>${escapeHtml(t("telemetry.exportJson"))}</button>
      </div>
      <form id="telemetry-otlp-form" class="telemetry-otlp-form">
        <input type="text" name="endpoint" placeholder="https://otlp.example.com:4318" value="${otlpEndpoint}" ${MIN}>
        <label><input type="checkbox" name="opt_in" ${otlpEnabled ? "checked" : ""} ${MIN}> ${escapeHtml(t("telemetry.optInOtlp"))}</label>
        <button type="submit" ${MIN}>${escapeHtml(t("telemetry.saveSettings"))}</button>
        <button type="button" data-action="telemetry-push" ${MIN}>${escapeHtml(t("telemetry.pushNow"))}</button>
      </form>
    </section>
    <section class="telemetry-section telemetry-diagnostics">
      <h3>PostHog Cloud EU Diagnostics &amp; Crash Reporting</h3>
      <label>
        <input type="checkbox" data-setting="diagnostics_enabled" ${state.diagnosticsEnabled ? "checked" : ""} ${MIN}>
        Enable anonymous diagnostics &amp; crash reporting (strict opt-in)
      </label>
      <p class="telemetry-privacy-note">
        Off by default. Prompts, API keys and file paths are NEVER uploaded.
        Setting <code>DO_NOT_TRACK=1</code> disables all diagnostics egress, even when this option is on.
      </p>
      <div class="telemetry-actions">
        <button type="button" data-action="telemetry-bug-report" ${MIN}>Report Issue (GitHub Draft)</button>
      </div>
    </section>
  </div>`;
}
