// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Crisp `fcode` wordmark with a deliberate, glitch-free micro-reveal.
//!
//! Resting state is the clean `fcode` lockup. Hover/focus reveals the playful
//! `f*ckcode` face; click/keyboard toggles a persistent reveal. Both faces
//! are stacked in the same grid cell so there is zero layout shift, and all
//! motion is disabled under `prefers-reduced-motion` or formal mode.

type Activity = "idle" | "thinking" | "working" | "swarm" | "success" | "error";

let targets: HTMLElement[] = [];
const boundTargets = new WeakSet<HTMLElement>();

function ensureMarkup(target: HTMLElement): void {
  if (target.querySelector(".wordmark-face")) return;
  const formal = target.dataset.formal || "fcode";
  const playful = target.dataset.playful || "f*ckcode";
  target.innerHTML = `<span class="wordmark-stack"><span class="wordmark-face wordmark-formal" aria-hidden="true">${formal}</span><span class="wordmark-face wordmark-playful" aria-hidden="true">${playful}</span></span>`;
}

function bindReveal(target: HTMLElement): void {
  if (boundTargets.has(target)) return;
  boundTargets.add(target);
  target.classList.add("wordmark");
  target.addEventListener("click", (event) => {
    event.preventDefault();
    const next = target.dataset.revealed !== "true";
    if (next) target.dataset.revealed = "true";
    else delete target.dataset.revealed;
    target.setAttribute("aria-pressed", String(next));
  });
  target.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    target.click();
  });
}

function paintStatic(): void {
  const welcome = document.querySelector<HTMLElement>("#welcome-wordmark");
  const dynamic =
    typeof document.querySelectorAll === "function"
      ? [...document.querySelectorAll<HTMLElement>("[data-wordmark]")]
      : [];
  const nodes = new Set<HTMLElement>([...targets, ...(welcome ? [welcome] : []), ...dynamic]);
  for (const target of nodes) {
    if (!target) continue;
    ensureMarkup(target);
    bindReveal(target);
    target.setAttribute("role", "button");
    if (target.getAttribute?.("aria-pressed") !== "true") target.setAttribute("aria-pressed", "false");
    target.setAttribute("aria-label", target.dataset.formal || "fcode");
    target.dataset.wordmark = target.dataset.formal || "fcode";
  }
}

/** Ensure every wordmark target renders the formal/playful stacked faces. */
export function startWordmark(elements: HTMLElement[], _isFormal: () => boolean): void {
  targets = elements;
  paintStatic();
}

/** Re-assert wordmark markup after theme, locale, or chat re-renders. */
export function refreshWordmark(): void {
  paintStatic();
}

/** Set the truthful mascot/activity state across the shell. */
export function setActivity(activity: Activity): void {
  for (const name of ["idle", "thinking", "working", "swarm", "success", "error"]) {
    document.body.classList.toggle(`activity-${name}`, name === activity);
  }
  document.body.dataset.activity = activity;
}
