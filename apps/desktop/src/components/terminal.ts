// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Integrated xterm.js PTY terminal & daemon log drawer.

import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { events } from "../bindings";
import { fetchDaemonLogTail, isTauri, spawnShell, writeShell } from "../api/client";
import { getTerminalTheme } from "../lib/themes";
import { resolvedThemeId, state } from "../state/store";

const term = new Terminal({
  convertEol: true,
  fontFamily: "Cascadia Code, JetBrains Mono, monospace",
  fontSize: 12,
  lineHeight: 1.25,
  cursorBlink: true,
});

const fitAddon = new FitAddon();
term.loadAddon(fitAddon);

export function applyTerminalTheme(): void {
  term.options.theme = getTerminalTheme(resolvedThemeId());
}

export function initTerminal(host: HTMLElement): void {
  term.open(host);
  if (isTauri()) {
    void events.ptyOutput.listen((event) => term.write(event.payload));
    term.onData((data) => {
      void writeShell(data);
    });
  }
  window.addEventListener("resize", () => fitAddon.fit());
}

export async function toggleTerminal(
  open: boolean | undefined,
  onNotify: (msg: string) => void,
): Promise<void> {
  const app = document.querySelector<HTMLElement>("#app");
  if (!app) return;
  const shouldOpen = open ?? !app.classList.contains("terminal-open");
  app.classList.toggle("terminal-open", shouldOpen);
  if (shouldOpen) {
    try {
      await spawnShell();
    } catch (error) {
      onNotify(`terminal failed: ${String(error)}`);
    }
    window.setTimeout(() => fitAddon.fit(), 200);
  }
}

export async function refreshDaemonLog(): Promise<void> {
  const target = document.querySelector<HTMLElement>("#daemon-log");
  if (!target) return;
  try {
    const tail = await fetchDaemonLogTail(200);
    target.textContent = tail || "daemon log is empty";
  } catch (error) {
    target.textContent = `log unavailable: ${String(error)}`;
  }
}

export function switchTerminalTab(tab: "pty" | "log"): void {
  state.terminalTab = tab;
  for (const button of document.querySelectorAll<HTMLButtonElement>("#terminal-drawer [data-terminal]")) {
    const active = button.dataset.terminal === state.terminalTab;
    button.classList.toggle("active", active);
    button.setAttribute("aria-selected", String(active));
  }
  const ptyEl = document.querySelector<HTMLElement>("#terminal");
  const logEl = document.querySelector<HTMLElement>("#daemon-log");
  if (ptyEl) ptyEl.hidden = state.terminalTab !== "pty";
  if (logEl) logEl.hidden = state.terminalTab !== "log";
  if (state.terminalTab === "log") void refreshDaemonLog();
}
