// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Static `fcode` wordmark rendering and truthful mascot/activity state.
//!
//! The wordmark is deliberately static and crisp: the legacy glitchy typing
//! morph and blinking caret were removed so the sidebar brand never stutters.

type Activity = "idle" | "thinking" | "working" | "swarm" | "success" | "error";

let targets: HTMLElement[] = [];

/** Paint every wordmark target as the static, accessible `fcode` (no timers). */
function paintStatic(): void {
  const welcome = document.querySelector<HTMLElement>("#welcome-wordmark");
  const nodes = new Set<HTMLElement>([...targets, ...(welcome ? [welcome] : [])]);
  for (const target of nodes) {
    target.textContent = "fcode";
    target.setAttribute("aria-label", "fcode");
  }
}

/** Ensure every wordmark target shows the static, crisp `fcode`. */
export function startWordmark(elements: HTMLElement[], _isFormal: () => boolean): void {
  targets = elements;
  paintStatic();
}

/** Re-assert the static wordmark after theme or formal-mode changes. */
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
