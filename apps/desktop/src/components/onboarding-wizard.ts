// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! First-run onboarding dialog (always skippable).
//!
//! Steps: language + theme, provider quick connect / config import, strict
//! opt-in telemetry, and a bundled internal MCP checklist. The caller owns
//! mounting of the returned overlay element.

import { apiGet, apiPatch, apiPost } from "../api/client";
import { renderBrandMarkMarkup } from "./brand-lockup";
import { isLocale, LOCALE_OPTIONS, t, type Locale } from "../i18n";
import { escapeHtml, type Json } from "../lib/format";
import { persistLocale, state } from "../state/store";
import type { ThemeId } from "../state/types";
import { pushManagedOverlay } from "../ui/overlay";

export interface OnboardingOptions {
  onThemeChange: (id: ThemeId) => void;
  onOpenImporter: () => void;
  onComplete: () => void;
  onConnectProvider?: () => void;
}

interface ThemeSwatch {
  id: ThemeId;
  label: string;
  dark: string;
  light: string;
}

const THEMES: ThemeSwatch[] = [
  { id: "dark", label: "Dark", dark: "#0e0f11", light: "#eceef2" },
  { id: "light", label: "Light", dark: "#fafaf9", light: "#111318" },
  { id: "tokyo-night", label: "Tokyo Night", dark: "#1a1b26", light: "#c0caf5" },
  { id: "catppuccin-mocha", label: "Catppuccin Mocha", dark: "#1e1e2e", light: "#cdd6f4" },
  { id: "gruvbox-dark", label: "Gruvbox Dark", dark: "#282828", light: "#ebdbb2" },
  { id: "nord", label: "Nord", dark: "#2e3440", light: "#d8dee9" },
  { id: "dracula", label: "Dracula", dark: "#282a36", light: "#f8f8f2" },
  { id: "solarized-light", label: "Solarized Light", dark: "#fdf6e3", light: "#073642" },
];

const BUNDLED_MCPS = [
  "fcode-filesystem",
  "fcode-git",
  "fcode-memory",
  "fcode-web",
  "fcode-diagnostics",
  "fcode-docs",
] as const;

function settingsUrl(): string {
  return `/api/v1/settings?cwd=${encodeURIComponent(state.cwd)}`;
}

function swatchMarkup(
  swatch: ThemeSwatch,
  active: ThemeId,
): string {
  return `<button type="button" class="onboarding-swatch${swatch.id === active ? " active" : ""}" data-onboarding-theme="${escapeHtml(swatch.id)}" title="${escapeHtml(swatch.label)}" aria-label="${escapeHtml(swatch.label)}">
    <span class="swatch-colors" style="background:${swatch.dark};color:${swatch.light}">Aa</span>
    <span class="swatch-name">${escapeHtml(swatch.label)}</span>
  </button>`;
}

export function renderOnboardingModal(opts: OnboardingOptions): HTMLElement {
  let step = 1;
  let locale: Locale = isLocale(state.locale) ? state.locale : "en";
  let theme: ThemeId = state.theme;
  let diagnosticsEnabled = state.diagnosticsEnabled;
  let mcpServers: string[] = [];
  let mcpLoaded = false;

  const overlay = document.createElement("div");
  overlay.className = "onboarding-modal";
  overlay.setAttribute("role", "dialog");
  overlay.setAttribute("aria-modal", "true");
  overlay.setAttribute("aria-label", t("onboarding.ariaLabel"));

  const card = document.createElement("div");
  card.className = "onboarding-card";
  overlay.appendChild(card);

  const stepper = (): string =>
    `<nav class="onboarding-stepper" aria-label="${escapeHtml(t("onboarding.progress"))}">${[
      t("onboarding.step.language"),
      t("onboarding.step.connect"),
      t("onboarding.step.privacy"),
      t("onboarding.step.tools"),
    ].map(
      (label, index) => {
        const number = index + 1;
        const stateClass = number === step ? " active" : number < step ? " done" : "";
        const ariaCurrent = number === step ? ' aria-current="step"' : "";
        return `<span class="onboarding-step${stateClass}"${ariaCurrent}><i>${number}</i><span>${escapeHtml(label)}</span></span>`;
      },
    ).join("")}</nav>`;

  const header = (): string =>
    `<header class="onboarding-header">
      <div class="onboarding-brand"><span class="onboarding-brand-mark" data-brand-slot="onboarding">${renderBrandMarkMarkup(24)}</span> fcode <span>v${escapeHtml(state.version)}</span></div>
      <h2>${escapeHtml(step === 1 ? t("onboarding.title") : step === 2 ? t("onboarding.heading.connect") : step === 3 ? t("onboarding.heading.privacy") : t("onboarding.heading.tools"))}</h2>
      <p>${escapeHtml(
        step === 1
          ? t("onboarding.subtitle")
          : step === 2
            ? t("onboarding.desc.connect")
            : step === 3
              ? t("onboarding.desc.privacy")
              : t("onboarding.desc.tools"),
      )}</p>
    </header>`;

  const stepOne = (): string =>
    `<section class="onboarding-body">
      <h3>${escapeHtml(t("settings.language"))}</h3>
      <div class="onboarding-choice-row">
        ${LOCALE_OPTIONS.map(
          (option) =>
            `<button type="button" class="onboarding-choice${locale === option.code ? " active" : ""}" data-onboarding-locale="${option.code}" lang="${option.code}">${escapeHtml(option.label)}</button>`,
        ).join("\n        ")}
      </div>
      <h3>${escapeHtml(t("settings.theme"))}</h3>
      <div class="onboarding-swatches">${THEMES.map((swatch) => swatchMarkup(swatch, theme)).join("")}</div>
    </section>`;

  const stepTwo = (): string =>
    `<section class="onboarding-body">
      <button type="button" class="onboarding-choice wide" data-onboarding-provider>
        <strong>${escapeHtml(t("onboarding.connectProvider"))}</strong>
        <span>${escapeHtml(t("onboarding.connectProviderDesc"))}</span>
      </button>
      <button type="button" class="onboarding-choice wide accent" data-onboarding-import>
        <strong>${escapeHtml(t("onboarding.importTitle"))}</strong>
        <span>${escapeHtml(t("onboarding.importDesc", { placeholder: "${IMPORT_SECRET_N}" }))}</span>
      </button>
      <p class="onboarding-hint">${escapeHtml(t("onboarding.skipLater"))}</p>
    </section>`;

  const stepThree = (): string =>
    `<section class="onboarding-body">
      <label class="onboarding-toggle">
        <input type="checkbox" data-onboarding-diagnostics data-onboarding-posthog${diagnosticsEnabled ? " checked" : ""}>
        <span><strong>${escapeHtml(t("onboarding.privacy.title"))}</strong><small>${escapeHtml(t("onboarding.privacy.summary"))}</small></span>
      </label>
      <div class="onboarding-privacy-note">
        <code>DO_NOT_TRACK=1</code> ${escapeHtml(t("onboarding.privacyNote"))}
      </div>
    </section>`;

  const stepFour = (): string => {
    const items = BUNDLED_MCPS.map((name) => {
      const active = mcpServers.some((server) => server.toLowerCase() === name);
      return `<li class="onboarding-mcp${active ? " active" : ""}">
        <span class="onboarding-mcp-check">${active ? "✓" : "·"}</span>
        <span><strong>${escapeHtml(name)}</strong><small>${escapeHtml(active ? t("onboarding.toolsActive") : t("onboarding.toolsReady"))}</small></span>
      </li>`;
    }).join("");
    return `<section class="onboarding-body">
      <ul class="onboarding-mcp-list">${items}</ul>
      <p class="onboarding-hint">${escapeHtml(t("onboarding.mcpReadyNote"))}</p>
    </section>`;
  };

  const footer = (): string =>
    `<footer class="onboarding-footer">
      <button type="button" class="ghost-button small" data-onboarding-skip>${escapeHtml(t("wizard.skip"))}</button>
      <div class="onboarding-footer-right">
        ${step > 1 ? `<button type="button" class="ghost-button small" data-onboarding-back>${escapeHtml(t("wizard.back"))}</button>` : ""}
        ${step < 4 ? `<button type="button" class="primary-button small" data-onboarding-next>${escapeHtml(t("wizard.next"))}</button>` : `<button type="button" class="primary-button small" data-onboarding-finish>${escapeHtml(t("common.done"))}</button>`}
      </div>
    </footer>`;

  let finished = false;
  let managedLayer: ReturnType<typeof pushManagedOverlay> | null = null;
  let pendingStepFocus = false;

  const paint = () => {
    card.innerHTML = `${stepper()}${header()}${
      step === 1 ? stepOne() : step === 2 ? stepTwo() : step === 3 ? stepThree() : stepFour()
    }${footer()}`;
    bind();
    if (pendingStepFocus) {
      pendingStepFocus = false;
      const focusTarget = card.querySelector<HTMLElement>(
        "[data-onboarding-next], [data-onboarding-finish], [data-onboarding-provider], [data-onboarding-diagnostics]",
      );
      focusTarget?.focus();
    }
  };

  const loadMcp = async () => {
    if (mcpLoaded) return;
    mcpLoaded = true;
    try {
      const response = await apiGet<{ servers?: Json[] }>("/api/v1/mcp");
      const servers = Array.isArray(response.servers) ? response.servers : [];
      mcpServers = servers
        .map((server) => String(server?.name ?? server?.id ?? ""))
        .filter(Boolean);
    } catch {
      // Daemon may be unavailable; bundled tools still render as "ready".
    }
    if (step === 4) paint();
  };

  const saveTelemetry = async () => {
    state.diagnosticsEnabled = diagnosticsEnabled;
    try {
      await apiPatch(settingsUrl(), {
        diagnostics_enabled: diagnosticsEnabled,
      });
      await apiPost<Json>("/api/v1/telemetry/diagnostics", {
        diagnostics_enabled: diagnosticsEnabled,
      });
    } catch {
      // Local preferences are still applied even when the daemon is offline.
    }
  };

  const finish = () => {
    if (finished) return;
    finished = true;
    state.onboardingCompleted = true;
    localStorage.setItem("fcode-onboarding-done", "1");
    void apiPatch(settingsUrl(), { onboarding_completed: true }).catch(() => {
      // Local completion marker is authoritative for the UI.
    });
    if (managedLayer) managedLayer.close();
    else overlay.remove();
    opts.onComplete();
  };

  const go = (next: number) => {
    step = Math.max(1, Math.min(4, next));
    pendingStepFocus = true;
    paint();
    if (step === 4) void loadMcp();
  };

  const bind = () => {
    card.querySelectorAll<HTMLElement>("[data-onboarding-locale]").forEach((button) => {
      button.addEventListener("click", () => {
        const nextLocale = button.dataset.onboardingLocale;
        if (!isLocale(nextLocale)) return;
        locale = nextLocale;
        persistLocale(locale);
        paint();
      });
    });

    card.querySelectorAll<HTMLElement>("[data-onboarding-theme]").forEach((button) => {
      button.addEventListener("click", () => {
        const id = button.dataset.onboardingTheme as ThemeId | undefined;
        if (!id) return;
        theme = id;
        state.theme = id;
        localStorage.setItem("fcode-theme", id);
        opts.onThemeChange(id);
        paint();
      });
    });

    card.querySelector<HTMLElement>("[data-onboarding-provider]")?.addEventListener("click", () => {
      if (opts.onConnectProvider) {
        opts.onConnectProvider();
        return;
      }
      document.dispatchEvent(new CustomEvent("fcode:open-provider-wizard", { bubbles: true }));
    });

    card.querySelector<HTMLElement>("[data-onboarding-import]")?.addEventListener("click", () => {
      opts.onOpenImporter();
    });

    card
      .querySelectorAll<HTMLInputElement>("[data-onboarding-diagnostics], [data-onboarding-posthog]")
      .forEach((input) => {
        input.addEventListener("change", (event) => {
          diagnosticsEnabled = (event.target as HTMLInputElement).checked;
        });
      });

    card.querySelector<HTMLElement>("[data-onboarding-back]")?.addEventListener("click", () => {
      go(step - 1);
    });

    card.querySelector<HTMLElement>("[data-onboarding-next]")?.addEventListener("click", () => {
      if (step === 3) void saveTelemetry();
      go(step + 1);
    });

    card.querySelector<HTMLElement>("[data-onboarding-finish]")?.addEventListener("click", () => {
      void saveTelemetry().then(finish);
    });

    card.querySelector<HTMLElement>("[data-onboarding-skip]")?.addEventListener("click", finish);
  };

  paint();
  if (!overlay.isConnected) document.body.appendChild(overlay);
  managedLayer = pushManagedOverlay(overlay, {
    dialog: card,
    initialFocus: card.querySelector<HTMLElement>(
      "[data-onboarding-locale].active, [data-onboarding-next], button",
    ),
    onClose: () => {
      if (!finished) {
        finished = true;
        state.onboardingCompleted = true;
        localStorage.setItem("fcode-onboarding-done", "1");
        void apiPatch(settingsUrl(), { onboarding_completed: true }).catch(() => {
          // Local completion marker is authoritative for the UI.
        });
        opts.onComplete();
      }
    },
  });
  return overlay;
}
