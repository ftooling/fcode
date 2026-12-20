// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Fuzzy `@` file-mention matching, token parsing, and highlighted markup.

export interface FuzzyMatch {
  file: string;
  score: number;
  indices: number[];
}

function charEquals(a: string, b: string): boolean {
  return a.toLowerCase() === b.toLowerCase();
}

function subsequenceIndices(hay: string, needle: string): number[] | null {
  const indices: number[] = [];
  let cursor = 0;
  for (const char of needle) {
    const space = char === " ";
    let found = -1;
    for (let index = cursor; index < hay.length; index += 1) {
      const candidate = hay[index]!;
      if (charEquals(candidate, char) || (space && candidate === "-")) {
        found = index;
        break;
      }
    }
    if (found < 0) return null;
    indices.push(found);
    cursor = found + 1;
  }
  return indices;
}

/** Return matched character indices for a fuzzy subsequence, or null. */
export function fuzzyIndices(file: string, query: string): number[] | null {
  const needle = query.trim().toLowerCase();
  if (!needle) return [];
  const hay = file.toLowerCase();
  const baseStart = hay.lastIndexOf("/") + 1;
  const base = hay.slice(baseStart);
  // Prefer the filename segment so "cmps" highlights composer.ts, not src.
  const baseDirect = base.indexOf(needle);
  if (baseDirect >= 0) {
    return Array.from({ length: needle.length }, (_, index) => baseStart + baseDirect + index);
  }
  const baseFuzzy = subsequenceIndices(base, needle);
  if (baseFuzzy) return baseFuzzy.map((index) => baseStart + index);
  const direct = hay.indexOf(needle);
  if (direct >= 0) {
    return Array.from({ length: needle.length }, (_, index) => direct + index);
  }
  return subsequenceIndices(hay, needle);
}

function scoreMatch(file: string, indices: number[], query: string): number {
  const lower = file.toLowerCase();
  const needle = query.trim().toLowerCase();
  const slash = lower.lastIndexOf("/");
  const baseStart = slash + 1;
  const base = lower.slice(baseStart);
  let score = 0;
  if (!needle) return score;
  if (base.startsWith(needle)) score += 120;
  else if (base.includes(needle)) score += 80;
  else if (lower.includes(needle)) score += 55;
  else if (indices.length > 0 && (indices[0] ?? 0) >= baseStart) score += 72;
  const first = indices[0] ?? 0;
  if (first === 0 || file[first - 1] === "/") score += 24;
  else if (first === baseStart) score += 18;
  for (let i = 1; i < indices.length; i += 1) {
    if (indices[i] === indices[i - 1]! + 1) score += 8;
  }
  // Prefer shallower paths and shorter names for equal matches.
  score -= Math.min(30, lower.split("/").length * 3);
  score -= Math.min(20, lower.length / 25);
  return score;
}

/** Fuzzy-rank files for the mention picker (case-insensitive). */
export function fuzzyMatchFiles(files: string[], query: string, limit = 12): FuzzyMatch[] {
  const needle = query.trim();
  const matches: FuzzyMatch[] = [];
  for (const file of files) {
    const indices = fuzzyIndices(file, needle);
    if (!indices) continue;
    matches.push({ file, score: scoreMatch(file, indices, needle), indices });
  }
  matches.sort((left, right) => {
    if (right.score !== left.score) return right.score - left.score;
    if (left.file.length !== right.file.length) return left.file.length - right.file.length;
    return left.file.localeCompare(right.file);
  });
  return matches.slice(0, Math.max(0, limit));
}

function escapeChar(char: string): string {
  if (char === "&") return "&amp;";
  if (char === "<") return "&lt;";
  if (char === ">") return "&gt;";
  if (char === '"') return "&quot;";
  if (char === "'") return "&#39;";
  return char;
}

/**
 * Render a file path with directory/filename classes and `<mark>` around
 * fuzzy-matched characters. Escapes every character before markup.
 */
export function renderHighlightedMention(file: string, query: string): string {
  const matched = new Set(fuzzyIndices(file, query) ?? []);
  const slash = file.lastIndexOf("/");
  let html = "";
  let currentClass = "";
  for (let index = 0; index < file.length; index += 1) {
    const char = file[index]!;
    const cls = slash >= 0 && index <= slash ? "mention-dir" : "mention-base";
    if (matched.has(index)) {
      if (currentClass) html += `</span>`;
      currentClass = "";
      html += `<mark>${escapeChar(char)}</mark>`;
      continue;
    }
    if (cls !== currentClass) {
      if (currentClass) html += `</span>`;
      currentClass = cls;
      html += `<span class="${cls}">`;
    }
    html += escapeChar(char);
  }
  if (currentClass) html += `</span>`;
  return html;
}

const MENTION_TOKEN = /(?:^|\s)@((?:\\.|[^\s@])+)/g;

/** Extract unique referenced files that exist in the workspace file list. */
export function parseMentionPaths(text: string, files: string[]): string[] {
  const known = new Set(files);
  const seen = new Set<string>();
  const out: string[] = [];
  for (const match of text.matchAll(MENTION_TOKEN)) {
    const raw = match[1] ?? "";
    const path = raw.replace(/\\(.)/g, "$1");
    if (known.has(path) && !seen.has(path)) {
      seen.add(path);
      out.push(path);
    }
  }
  return out;
}

/** Escape spaces in a mention token so `@` paths stay a single token. */
export function mentionToken(path: string): string {
  return `@${path.replace(/([\\\s@])/g, "\\$1")}`;
}
