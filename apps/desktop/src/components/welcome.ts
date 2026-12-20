// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
import { t } from "../i18n";
import { escapeHtml, workspaceName } from "../lib/format";
import type { UiState } from "../state/types";
import { hasReadyChatModel } from "../state/store";
import { renderDualMascotHero } from "./mascot";
import { WORDMARK, renderWordmarkMarkup } from "./brand-lockup";

const STARTER_ONBOARD_PROMPT =
  "Read the repository architecture and write a concise onboarding note in docs/ONBOARDING.md.";
const STARTER_FIX_PROMPT =
  "Run the local test suite, diagnose the first failure, fix it with the smallest correct change, and prove the fix.";
const STARTER_RESEARCH_PROMPT =
  "Research how the provider router enforces the strict allowlist and produce a structured report with file references.";
const STARTER_SHIP_PROMPT =
  "Plan and implement a small feature, then run the relevant tests and report evidence.";

function firstText(
  record: Record<string, unknown>,
  keys: string[],
): string {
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

function modelIsReady(model: unknown): boolean {
  if (!model || typeof model !== "object") {
    return false;
  }
  const record = model as Record<string, unknown>;
  if (
    record.ready === true ||
    record.isReady === true ||
    record.available === true ||
    record.isAvailable === true
  ) {
    return true;
  }
  const status = record.status ?? record.state ?? record.readiness;
  return typeof status === "string" && status.toLowerCase() === "ready";
}

export function renderWelcomeMarkup(state: UiState): string {
  const record = state as unknown as Record<string, unknown>;
  const branch =
    firstText(record, ["branch", "gitBranch", "git_branch", "currentBranch"]) ||
    "main";
  const permissionMode =
    firstText(record, [
      "permissionMode",
      "permission_mode",
      "permission",
      "mode",
    ]) || "ask";
  const cwd = typeof state.cwd === "string" ? state.cwd : "";
  const kicker = `${branch} · ${workspaceName(cwd)} · ${permissionMode}`;

  const quickActions = [
    {
      action: "custom-provider",
      label: escapeHtml(t("welcome.quick.provider")),
    },
    {
      action: "open-automations-studio",
      label: escapeHtml(t("welcome.quick.automations")),
    },
    {
      action: "open-settings-hub",
      label: escapeHtml(t("welcome.quick.settings")),
    },
  ];

  const starterCards = [
    {
      prompt: STARTER_ONBOARD_PROMPT,
      title: escapeHtml(t("welcome.starter.onboard.title")),
      description: escapeHtml(t("welcome.starter.onboard.desc")),
    },
    {
      prompt: STARTER_FIX_PROMPT,
      title: escapeHtml(t("welcome.starter.fix.title")),
      description: escapeHtml(t("welcome.starter.fix.desc")),
    },
    {
      prompt: STARTER_RESEARCH_PROMPT,
      title: escapeHtml(t("welcome.starter.research.title")),
      description: escapeHtml(t("welcome.starter.research.desc")),
    },
    {
      prompt: STARTER_SHIP_PROMPT,
      title: escapeHtml(t("welcome.starter.ship.title")),
      description: escapeHtml(t("welcome.starter.ship.desc")),
    },
  ];

  const quickActionsMarkup = quickActions
    .map(
      (item) =>
        `<button type="button" class="ghost-button small welcome-quick-action" data-action="${escapeHtml(item.action)}">${item.label}</button>`,
    )
    .join("");

  const starterCardsMarkup = starterCards
    .map(
      (card) =>
        `<button type="button" class="welcome-card" data-example="${escapeHtml(card.prompt)}"><strong class="welcome-card-title">${card.title}</strong><span class="welcome-card-desc">${card.description}</span></button>`,
    )
    .join("");

  return `<div class="chat-inner"><section class="welcome" aria-label="${escapeHtml(t("welcome.getStarted"))}"><div class="welcome-hero">${renderDualMascotHero(state.activity === "error" ? "error" : "idle")}<div class="welcome-copy"><div class="welcome-kicker">${escapeHtml(kicker)}</div><h1 class="welcome-title"><span id="welcome-wordmark" class="brand-name wordmark" role="button" tabindex="0" aria-pressed="false" aria-label="${WORDMARK.formal}" data-formal="${WORDMARK.formal}" data-playful="${WORDMARK.playful}">${renderWordmarkMarkup()}</span></h1><p class="welcome-subtitle">${escapeHtml(t("welcome.subtitle"))}</p></div></div><div class="welcome-quick-actions">${quickActionsMarkup}</div><div class="welcome-grid">${starterCardsMarkup}</div></section></div>`;
}

export async function handleStarterPrompt(
  promptText: string,
  state: UiState,
  callbacks: {
    onSend: (text: string) => Promise<void>;
    onOpenProviderWizard: () => void;
    onNotify: (msg: string) => void;
  },
): Promise<void> {
  if (!state.daemonOnline && !hasReadyChatModel()) {
    const record = state as unknown as Record<string, unknown>;
    const models = Array.isArray(record.models) ? record.models : [];
    if (models.length > 0 && !models.some((model) => modelIsReady(model))) {
      callbacks.onNotify(t("welcome.noReadyModel"));
      callbacks.onOpenProviderWizard();
      return;
    }
  }
  await callbacks.onSend(promptText);
}
