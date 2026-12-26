// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! OpenCode-style bottom-left activity scanner with locale and visibility awareness.

import { t } from "../i18n";

const COLORS = ["#5cc8c2", "#b48ead", "#ff7a59", "#f5c451"];
let timer = 0;
let started = 0;
let active = false;
let label = "";
let tokens = 0;
let visibilityBound = false;

function localizedPhase(raw: string): string {
  const normalized = raw.trim();
  if (!normalized || normalized.toLowerCase() === "thinking") {
    return t("status.thinking").toLowerCase();
  }
  return normalized;
}

function scheduleTimer(): void {
  window.clearInterval(timer);
  timer = 0;
  if (active && !document.hidden) {
    timer = window.setInterval(paint, 100);
  }
}

function ensureVisibilityListener(): void {
  if (visibilityBound || typeof document === "undefined") return;
  visibilityBound = true;
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
      window.clearInterval(timer);
      timer = 0;
    } else if (active) {
      scheduleTimer();
      paint();
    }
  });
}

function reduced(): boolean {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches
    || document.body.classList.contains("reduce-motion");
}

function paint(): void {
  const bar = document.querySelector<HTMLElement>("#working-bar");
  const scanner = document.querySelector<HTMLElement>("#working-scanner");
  const labelNode = document.querySelector<HTMLElement>("#working-label");
  const timerNode = document.querySelector<HTMLElement>("#working-timer");
  const speed = document.querySelector<HTMLElement>("#working-speed");
  if (!bar || !scanner || !labelNode || !timerNode || !speed) return;
  bar.hidden = !active;
  if (!active) return;
  if (reduced()) {
    scanner.textContent = "▪▪▪▪";
    scanner.style.color = "var(--text-faint)";
  } else {
    const tick = Math.floor(performance.now() / 110);
    scanner.replaceChildren(...Array.from({ length: 6 }, (_, index) => {
      const lit = Math.abs(index - (tick % 10)) <= 1;
      const span = document.createElement("span");
      span.textContent = lit ? "■" : "▪";
      span.style.color = lit ? COLORS[(index + Math.floor(tick / 2)) % COLORS.length] : "var(--text-faint)";
      return span;
    }));
  }
  labelNode.textContent = t("composer.working", { phase: localizedPhase(label) });
  const seconds = Math.max(0, (performance.now() - started) / 1000);
  timerNode.textContent = seconds >= 60
    ? `${Math.floor(seconds / 60)}m ${String(Math.floor(seconds % 60)).padStart(2, "0")}s`
    : `${seconds.toFixed(1)}s`;
  speed.textContent = tokens > 0 && seconds > 0.25 ? `${(tokens / seconds).toFixed(1)} tok/s` : "";
}

/** Begin or update the scanner. */
export function startWorking(nextLabel: string, nextTokens = 0): void {
  ensureVisibilityListener();
  if (!active) started = performance.now();
  active = true;
  label = nextLabel.trim();
  tokens = nextTokens;
  scheduleTimer();
  paint();
}

/** Update the phase without resetting the timer. */
export function updateWorking(nextLabel: string, nextTokens = 0): void {
  ensureVisibilityListener();
  label = nextLabel.trim() || label;
  tokens = nextTokens;
  if (active && !document.hidden) paint();
}

/** Stop the scanner and hide the bar. */
export function stopWorking(): void {
  active = false;
  window.clearInterval(timer);
  timer = 0;
  const bar = document.querySelector<HTMLElement>("#working-bar");
  if (bar) bar.hidden = true;
}
