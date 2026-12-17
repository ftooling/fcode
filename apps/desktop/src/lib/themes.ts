// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Theme engine: ordered theme options, light/dark classification, and
//! matched xterm.js terminal palettes for every concrete desktop theme.

import type { ITheme } from "@xterm/xterm";
import type { ThemeId } from "../state/types";

export type { ThemeId };

export type ConcreteThemeId = Exclude<ThemeId, "system">;

export interface ThemeOption {
  id: ThemeId;
  label: string;
}

/** Ordered theme choices shown in settings and onboarding. */
export const THEME_OPTIONS: ReadonlyArray<ThemeOption> = [
  { id: "dark", label: "Obsidian Dark" },
  { id: "light", label: "Paper Light" },
  { id: "tokyo-night", label: "Tokyo Night" },
  { id: "catppuccin-mocha", label: "Catppuccin Mocha" },
  { id: "gruvbox-dark", label: "Gruvbox Dark" },
  { id: "nord", label: "Nord" },
  { id: "dracula", label: "Dracula" },
  { id: "solarized-light", label: "Solarized Light" },
  { id: "system", label: "System" },
];

/** Crisp xterm.js palettes matched one-to-one to the concrete UI themes. */
export const TERMINAL_THEMES: Record<ConcreteThemeId, ITheme> = {
  dark: {
    background: "#0e0f11",
    foreground: "#eceef2",
    cursor: "#5cc8c2",
    selectionBackground: "#1e4d4a",
    black: "#17181c",
    red: "#ff4d4d",
    green: "#7dd3a8",
    yellow: "#f5c451",
    blue: "#6ea8ff",
    magenta: "#b48ead",
    cyan: "#5cc8c2",
    white: "#eceef2",
    brightBlack: "#98a0ae",
    brightRed: "#ff6b6b",
    brightGreen: "#a5e3c0",
    brightYellow: "#ffd97a",
    brightBlue: "#9ec2ff",
    brightMagenta: "#d0b4cb",
    brightCyan: "#8fe3de",
    brightWhite: "#ffffff",
  },
  light: {
    background: "#ffffff",
    foreground: "#111318",
    cursor: "#167d78",
    selectionBackground: "#c7e8e5",
    black: "#1b1d22",
    red: "#c62f3c",
    green: "#167a52",
    yellow: "#8a5d05",
    blue: "#1d5fc4",
    magenta: "#72557a",
    cyan: "#167d78",
    white: "#d9d9d6",
    brightBlack: "#4f5866",
    brightRed: "#dd3b47",
    brightGreen: "#1f9466",
    brightYellow: "#a87408",
    brightBlue: "#2f74d6",
    brightMagenta: "#8a6b94",
    brightCyan: "#1f9a94",
    brightWhite: "#ffffff",
  },
  "tokyo-night": {
    background: "#1a1b26",
    foreground: "#c0caf5",
    cursor: "#c0caf5",
    selectionBackground: "#283457",
    black: "#15161e",
    red: "#f7768e",
    green: "#9ece6a",
    yellow: "#e0af68",
    blue: "#7aa2f7",
    magenta: "#bb9af7",
    cyan: "#7dcfff",
    white: "#a9b1d6",
    brightBlack: "#5a6285",
    brightRed: "#ff7a93",
    brightGreen: "#ace38a",
    brightYellow: "#f2c98a",
    brightBlue: "#8aa8ff",
    brightMagenta: "#caa6ff",
    brightCyan: "#9adfff",
    brightWhite: "#c0caf5",
  },
  "catppuccin-mocha": {
    background: "#1e1e2e",
    foreground: "#cdd6f4",
    cursor: "#f5e0dc",
    selectionBackground: "#45475a",
    black: "#45475a",
    red: "#f38ba8",
    green: "#a6e3a1",
    yellow: "#f9e2af",
    blue: "#89b4fa",
    magenta: "#cba6f7",
    cyan: "#94e2d5",
    white: "#bac2de",
    brightBlack: "#585b70",
    brightRed: "#eba0ac",
    brightGreen: "#a6e3a1",
    brightYellow: "#f9e2af",
    brightBlue: "#89b4fa",
    brightMagenta: "#f5c2e7",
    brightCyan: "#94e2d5",
    brightWhite: "#a6adc8",
  },
  "gruvbox-dark": {
    background: "#282828",
    foreground: "#ebdbb2",
    cursor: "#ebdbb2",
    selectionBackground: "#504945",
    black: "#1d2021",
    red: "#fb4934",
    green: "#b8bb26",
    yellow: "#fabd2f",
    blue: "#83a598",
    magenta: "#d3869b",
    cyan: "#8ec07c",
    white: "#ebdbb2",
    brightBlack: "#928374",
    brightRed: "#ff6b5e",
    brightGreen: "#cdd13d",
    brightYellow: "#ffd24d",
    brightBlue: "#9fc6b8",
    brightMagenta: "#e09eb8",
    brightCyan: "#abe09a",
    brightWhite: "#fbf1c7",
  },
  nord: {
    background: "#2e3440",
    foreground: "#d8dee9",
    cursor: "#d8dee9",
    selectionBackground: "#4c566a",
    black: "#3b4252",
    red: "#bf616a",
    green: "#a3be8c",
    yellow: "#ebcb8b",
    blue: "#81a1c1",
    magenta: "#b48ead",
    cyan: "#88c0d0",
    white: "#e5e9f0",
    brightBlack: "#616e88",
    brightRed: "#d06f79",
    brightGreen: "#b1d196",
    brightYellow: "#f0d48f",
    brightBlue: "#8fb0d1",
    brightMagenta: "#c09ec4",
    brightCyan: "#9ad0da",
    brightWhite: "#eceff4",
  },
  dracula: {
    background: "#282a36",
    foreground: "#f8f8f2",
    cursor: "#f8f8f2",
    selectionBackground: "#44475a",
    black: "#21222c",
    red: "#ff5555",
    green: "#50fa7b",
    yellow: "#f1fa8c",
    blue: "#bd93f9",
    magenta: "#ff79c6",
    cyan: "#8be9fd",
    white: "#f8f8f2",
    brightBlack: "#6272a4",
    brightRed: "#ff6e6e",
    brightGreen: "#69ff94",
    brightYellow: "#ffffa5",
    brightBlue: "#d6acff",
    brightMagenta: "#ff92df",
    brightCyan: "#a4ffff",
    brightWhite: "#ffffff",
  },
  "solarized-light": {
    background: "#fdf6e3",
    foreground: "#586e75",
    cursor: "#268bd2",
    selectionBackground: "#eee8d5",
    black: "#073642",
    red: "#dc322f",
    green: "#859900",
    yellow: "#b58900",
    blue: "#268bd2",
    magenta: "#d33682",
    cyan: "#2aa198",
    white: "#eee8d5",
    brightBlack: "#002b36",
    brightRed: "#cb4b16",
    brightGreen: "#93a1a1",
    brightYellow: "#657b83",
    brightBlue: "#839496",
    brightMagenta: "#6c71c4",
    brightCyan: "#586e75",
    brightWhite: "#fdf6e3",
  },
};

function systemTerminalTheme(): ITheme {
  try {
    const prefersLight =
      typeof globalThis.matchMedia === "function" &&
      globalThis.matchMedia("(prefers-color-scheme: light)").matches;
    return TERMINAL_THEMES[prefersLight ? "light" : "dark"];
  } catch {
    return TERMINAL_THEMES.dark;
  }
}

/**
 * Terminal palette for a theme id. `system` (and unknown ids) resolve via
 * `prefers-color-scheme` when available, falling back to Obsidian Dark so
 * the result is deterministic in non-DOM environments. A fresh copy is
 * returned so callers may mutate xterm options without poisoning the table.
 */
export function getTerminalTheme(id: ThemeId | string): ITheme {
  if (id === "system") return { ...systemTerminalTheme() };
  if (id === "paper-light") return { ...TERMINAL_THEMES.light };
  if (id === "obsidian-dark") return { ...TERMINAL_THEMES.dark };
  const theme = TERMINAL_THEMES[id as ConcreteThemeId];
  return { ...(theme ?? TERMINAL_THEMES.dark) };
}
