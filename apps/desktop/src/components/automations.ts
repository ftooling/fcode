// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import type { ScheduleJob, UiState } from "../state/types";

export interface AutomationSuggestion {
  id: string;
  titleKey: string;
  fallbackTitle: string;
  title: string;
  description: string;
  cron: string;
  prompt: string;
  cadence: string;
}

export const DEFAULT_AUTOMATION_SUGGESTIONS: AutomationSuggestion[] = [
  {
    id: "morning-briefing",
    titleKey: "automation.sug.dailyPr.title",
    fallbackTitle: "Morning briefing",
    title: "Morning briefing",
    description: "A focused summary to start the working day.",
    cron: "0 9 * * 1-5",
    prompt:
      "Summarize overnight changes, failing checks, and the top priorities for today.",
    cadence: "Weekdays at 09:00",
  },
  {
    id: "dependency-watch",
    titleKey: "automation.sug.deps.title",
    fallbackTitle: "Dependency watch",
    title: "Dependency watch",
    description: "Keep dependency changes visible before they surprise you.",
    cron: "0 8 * * 1",
    prompt:
      "Check dependency and lockfile changes, highlight notable updates, and report anything that needs attention.",
    cadence: "Mondays at 08:00",
  },
  {
    id: "weekly-review",
    titleKey: "automation.sug.release.title",
    fallbackTitle: "Weekly review",
    title: "Weekly review",
    description: "Close the week with evidence and a clear next step.",
    cron: "0 17 * * 5",
    prompt:
      "Review recent commits, test results, and open follow-ups, then produce a concise weekly summary.",
    cadence: "Fridays at 17:00",
  },
  {
    id: "health-check",
    titleKey: "automation.sug.security.title",
    fallbackTitle: "Health check",
    title: "Health check",
    description: "Run a quick sanity pass and surface blockers early.",
    cron: "0 */6 * * *",
    prompt:
      "Run quick sanity checks, inspect recent failures, and report only actionable findings.",
    cadence: "Every 6 hours",
  },
];

function suggestionKeyPrefix(id: string): string {
  if (id === "morning-briefing") return "automation.sug.dailyPr";
  if (id === "dependency-watch") return "automation.sug.deps";
  if (id === "weekly-review") return "automation.sug.release";
  return "automation.sug.security";
}

function localizedSuggestionField(
  suggestion: AutomationSuggestion,
  field: "title" | "desc" | "cadence" | "prompt",
  fallback: string,
): string {
  const key = `${suggestionKeyPrefix(suggestion.id)}.${field}`;
  const value = t(key);
  return value && value !== key ? value : fallback;
}

function recordOf(value: unknown): Record<string, unknown> {
  return value && typeof value === "object"
    ? (value as Record<string, unknown>)
    : {};
}

function firstText(record: Record<string, unknown>, keys: string[]): string {
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "string" && value.length > 0) {
      return value;
    }
    if (typeof value === "number" && Number.isFinite(value)) {
      return String(value);
    }
  }
  return "";
}

interface NormalizedSchedule {
  id: string;
  title: string;
  cron: string;
  humanSchedule: string;
  prompt: string;
  model: string;
  enabled: boolean;
}

function normalizeSchedule(
  schedule: ScheduleJob,
  index: number,
): NormalizedSchedule {
  const record = recordOf(schedule);
  const enabledRaw =
    record.enabled ?? record.active ?? record.isEnabled ?? record.is_enabled;
  let enabled = true;
  if (typeof enabledRaw === "boolean") {
    enabled = enabledRaw;
  } else if (typeof enabledRaw === "string") {
    const normalized = enabledRaw.toLowerCase();
    enabled = !(
      normalized === "false" ||
      normalized === "disabled" ||
      normalized === "paused" ||
      normalized === "inactive" ||
      normalized === "0"
    );
  } else if (typeof enabledRaw === "number") {
    enabled = enabledRaw !== 0;
  }
  return {
    id: firstText(record, ["id", "scheduleId", "jobId", "routineId"]) || String(index),
    title:
      firstText(record, ["title", "name", "label"]) || t("automation.untitled"),
    cron: firstText(record, [
      "cron",
      "cronExpression",
      "cron_expression",
      "expression",
      "schedule",
    ]),
    humanSchedule: firstText(record, [
      "human_schedule",
      "humanSchedule",
      "human",
      "cadence",
      "scheduleLabel",
    ]),
    prompt:
      firstText(record, ["prompt", "instruction", "text", "content"]) || "",
    model:
      firstText(record, ["model", "modelRoute", "route", "modelId"]) || "",
    enabled,
  };
}

function extractSchedules(state: UiState): ScheduleJob[] {
  const record = recordOf(state);
  const raw =
    record.schedules ?? record.automations ?? record.routines ?? record.jobs;
  return Array.isArray(raw) ? (raw as ScheduleJob[]) : [];
}

function scheduleCardMarkup(schedule: ScheduleJob, index: number): string {
  const item = normalizeSchedule(schedule, index);
  const id = escapeHtml(item.id);
  const enabledLabel = item.enabled ? t("automation.enabledBadge") : t("automation.pausedBadge");
  const toggleTitle = item.enabled ? t("common.disable") : t("common.enable");
  return `<article class="schedule-card routine-card automation-card" data-schedule-id="${id}" data-id="${id}"><div class="automation-card-head"><strong class="schedule-title routine-title">${escapeHtml(item.title)}</strong><span class="badge ${item.enabled ? "ready" : ""}" data-enabled="${item.enabled}">${enabledLabel}</span></div>${item.cron ? `<div class="schedule-cron cron-expression"><span class="badge">${escapeHtml(item.cron)}</span></div>` : ""}${item.humanSchedule ? `<div class="schedule-human human_schedule human-schedule hint">${escapeHtml(item.humanSchedule)}</div>` : ""}${item.prompt ? `<p class="schedule-prompt">${escapeHtml(item.prompt)}</p>` : ""}${item.model ? `<div class="schedule-model hint">${escapeHtml(item.model)}</div>` : ""}<div class="automation-card-actions"><button type="button" class="ghost-button small" data-action="schedule-run" data-schedule-id="${id}" data-id="${id}" style="min-height:28px">${escapeHtml(t("automation.runNow"))}</button><button type="button" class="ghost-button small" data-action="schedule-edit-planner" data-schedule-id="${id}" data-id="${id}" style="min-height:28px">${escapeHtml(t("automation.editWithPlanner"))}</button><button type="button" class="ghost-button small" data-action="schedule-toggle" data-schedule-id="${id}" data-id="${id}" data-enabled="${item.enabled}" aria-pressed="${item.enabled}" title="${toggleTitle}" style="min-height:28px">${escapeHtml(item.enabled ? t("automation.pause") : t("automation.resume"))}</button><button type="button" class="ghost-button small danger" data-action="schedule-remove" data-schedule-id="${id}" data-id="${id}" style="min-height:28px">${escapeHtml(t("common.remove"))}</button></div></article>`;
}

interface NormalizedDraft {
  title: string;
  cron: string;
  humanSchedule: string;
  prompt: string;
  model: string;
}

function describeCron(cron: string): string {
  if (cron === "0 9 * * 1-5") return t("automation.cronWeekdays");
  if (cron === "0 10 * * 1" || cron === "0 8 * * 1") return t("automation.cronMondays");
  if (cron === "0 17 * * 5") return t("automation.cronFridays");
  if (cron === "0 9 * * *") return t("automation.cronDaily");
  if (cron === "0 * * * *") return t("automation.cronHourly");
  if (cron.startsWith("*/") && cron.endsWith(" * * * *")) {
    const n = cron.slice(2, -8);
    return t("automation.cronEveryN", { n });
  }
  return cron;
}

function normalizeDraft(state: UiState): NormalizedDraft | null {
  const record = recordOf(state);
  const raw =
    record.automationDraft ??
    record.automation_draft ??
    record.draftAutomation ??
    record.draft;
  if (!raw || typeof raw !== "object") {
    return null;
  }
  const draft = recordOf(raw);
  const cron = firstText(draft, ["cron", "cronExpression", "cron_expression", "expression", "schedule"]);
  const rawModel = firstText(draft, ["model", "modelRoute", "route", "modelId"]);
  return {
    title: firstText(draft, ["title", "name", "label"]),
    cron,
    humanSchedule:
      firstText(draft, ["human_schedule", "humanSchedule", "human", "cadence", "schedule_summary", "scheduleLabel"]) ||
      describeCron(cron),
    prompt: firstText(draft, ["prompt", "instruction", "text", "description", "content"]),
    model: rawModel.split("#")[0],
  };
}

function draftMarkup(draft: NormalizedDraft, suffix = ""): string {
  return `<div class="automation-draft settings-card" id="automation-studio-draft${suffix}"><h3>${escapeHtml(t("automation.planner"))}</h3><div class="automation-draft-preview draft-preview"><strong class="draft-title">${escapeHtml(draft.title)}</strong><span class="badge draft-cron">${escapeHtml(draft.cron)}</span><span class="badge draft-human-schedule human_schedule">${escapeHtml(draft.humanSchedule)}</span><span class="badge draft-model">${escapeHtml(draft.model)}</span><p class="draft-prompt">${escapeHtml(draft.prompt)}</p></div><div class="automation-draft-fields"><label>${escapeHtml(t("automation.fieldTitle"))}<input id="automation-draft-title${suffix}" name="title" data-field="title" type="text" value="${escapeHtml(draft.title)}" /></label><label>${escapeHtml(t("automation.fieldCron"))}<input id="automation-draft-cron${suffix}" name="cron" data-field="cron" type="text" value="${escapeHtml(draft.cron)}" /></label><label>${escapeHtml(t("automation.humanSchedule"))}<input id="automation-draft-human-schedule${suffix}" name="human_schedule" data-field="human_schedule" class="human_schedule" type="text" value="${escapeHtml(draft.humanSchedule)}" /></label><label>${escapeHtml(t("automation.fieldPrompt"))}<textarea id="automation-draft-prompt${suffix}" name="prompt" data-field="prompt">${escapeHtml(draft.prompt)}</textarea></label><label>${escapeHtml(t("automation.fieldModel"))}<input id="automation-draft-model${suffix}" name="model" data-field="model" type="text" value="${escapeHtml(draft.model)}" /></label></div><div class="modal-actions"><button type="button" class="ghost-button" data-action="close-automations-studio" style="min-height:28px">${escapeHtml(t("common.cancel"))}</button><button type="button" class="ghost-button" data-action="automation-refine-chat" style="min-height:28px">${escapeHtml(t("automation.refineInChat"))}</button><button type="button" class="primary-button" data-action="automation-apply" style="min-height:28px">${escapeHtml(t("automation.saveActivate"))}</button></div></div>`;
}

function suggestionCardMarkup(suggestion: AutomationSuggestion): string {
  const sTitle = localizedSuggestionField(suggestion, "title", suggestion.fallbackTitle);
  const sCadence = localizedSuggestionField(suggestion, "cadence", suggestion.cadence);
  const sDesc = localizedSuggestionField(suggestion, "desc", suggestion.description);
  const sPrompt = localizedSuggestionField(suggestion, "prompt", suggestion.prompt);
  return `<article class="automation-suggestion-card automation-card" data-automation-suggestion="${escapeHtml(suggestion.id)}" data-suggestion-id="${escapeHtml(suggestion.id)}"><div class="automation-card-head"><strong class="suggestion-title">${escapeHtml(sTitle)}</strong><span class="badge suggestion-cron">${escapeHtml(suggestion.cron)}</span></div><div class="suggestion-cadence hint">${escapeHtml(sCadence)}</div><p class="suggestion-description">${escapeHtml(sDesc)}</p><p class="suggestion-prompt hint">${escapeHtml(sPrompt)}</p><div class="automation-card-actions"><button type="button" class="ghost-button small suggestion-use" data-action="use-automation-suggestion" data-suggestion-id="${escapeHtml(suggestion.id)}" style="min-height:28px">${escapeHtml(t("welcome.card.action"))}</button></div></article>`;
}

function renderAutomationsStudioMarkup(state: UiState, opts: { showClose: boolean; suffix?: string }): string {
  const suffix = opts.suffix ?? "";
  const schedules = extractSchedules(state);
  const schedulesMarkup =
    schedules.length > 0
      ? schedules.map((schedule, index) => scheduleCardMarkup(schedule, index)).join("")
      : `<p class="schedules-empty empty-state">${escapeHtml(t("automation.noActive"))}</p>`;
  const draft = normalizeDraft(state);
  const draftSection = draft ? draftMarkup(draft, suffix) : "";
  const suggestionCardsMarkup = DEFAULT_AUTOMATION_SUGGESTIONS.map(
    (suggestion) => suggestionCardMarkup(suggestion),
  ).join("");

  return `<div class="automation-studio ${opts.showClose ? "automation-studio-modal" : "automation-studio-page"}">
    <div class="settings-row">
      <div>
        <h2>${escapeHtml(t("automation.title"))}</h2>
        <p>${escapeHtml(t("automation.plannerPlaceholder"))}</p>
      </div>
      ${opts.showClose ? `<button type="button" class="icon-button" data-close-modal="1" aria-label="${escapeHtml(t("common.close"))}">×</button>` : ""}
    </div>
    <form id="automation-studio-nl-form${suffix}" class="automation-studio-bar">
      <label class="sr-only" for="automation-studio-input${suffix}">${escapeHtml(t("automation.planner"))}</label>
      <input id="automation-studio-input${suffix}" name="prompt" type="text" placeholder="${escapeHtml(t("automation.plannerPlaceholder"))}" autocomplete="off" />
      <button type="submit" class="primary-button" data-action="plan-automation">${escapeHtml(t("automation.planWithAi"))}</button>
    </form>
    ${draftSection}
    <section class="active-routines-section">
      <div class="section-title"><span>${escapeHtml(t("automation.active"))}</span></div>
      <div class="automation-grid">${schedulesMarkup}</div>
    </section>
    <section class="suggested-automations-section">
      <div class="section-title"><span>${escapeHtml(t("automation.suggestions"))}</span></div>
      <div class="automation-grid">${suggestionCardsMarkup}</div>
    </section>
  </div>`;
}

export function renderAutomationsStudioModal(state: UiState): string {
  return renderAutomationsStudioMarkup(state, { showClose: true });
}

export function renderAutomationsPage(state: UiState): string {
  return `<div class="settings-page automations-page">
    ${renderAutomationsStudioMarkup(state, { showClose: false, suffix: "-page" })}
  </div>`;
}
