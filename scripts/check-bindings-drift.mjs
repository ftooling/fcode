#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Deterministic Tauri command/bindings drift guard. Parses the Rust
// collect_commands! list and #[tauri::command] signatures, then verifies
// apps/desktop/src/bindings.ts exposes the exact same camelCase commands and
// parameters. Also rejects ad-hoc invoke() bypasses in Desktop source.

import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const rustLib = join(root, "apps/desktop/src-tauri/src/lib.rs");
const bindingsPath = join(root, "apps/desktop/src/bindings.ts");
const desktopSrc = join(root, "apps/desktop/src");

const INJECTED_TYPES = ["State", "AppHandle", "Window", "WebviewWindow", "Session"];

export function camelCase(name) {
  return name.replace(/_([a-z0-9])/g, (_, ch) => ch.toUpperCase());
}

function splitTopLevel(text) {
  const parts = [];
  let current = "";
  let depth = 0;
  for (const ch of text) {
    if ("<([{".includes(ch)) depth += 1;
    if (">)]}".includes(ch)) depth -= 1;
    if (ch === "," && depth === 0) {
      parts.push(current);
      current = "";
      continue;
    }
    current += ch;
  }
  if (current.trim()) parts.push(current);
  return parts.map((part) => part.trim()).filter(Boolean);
}

/** Parse Rust command functions from lib.rs. */
export function parseRustCommands(source) {
  const collect = /collect_commands!\s*\[([\s\S]*?)\]/.exec(source);
  if (!collect) throw new Error("collect_commands! block not found in lib.rs");
  const names = collect[1]
    .split(",")
    .map((name) => name.trim())
    .filter(Boolean);
  const commands = new Map();
  for (const name of names) {
    const pattern = new RegExp(
      `#\\[tauri::command\\]\\s*#\\[specta::specta\\]\\s*(?:pub\\s+)?(?:async\\s+)?fn\\s+${name}\\s*\\(([\\s\\S]*?)\\)\\s*->`,
    );
    const match = pattern.exec(source);
    if (!match) {
      commands.set(name, null);
      continue;
    }
    const params = splitTopLevel(match[1])
      .map((raw) => {
        const colon = raw.indexOf(":");
        if (colon < 0) return null;
        const paramName = raw.slice(0, colon).trim().replace(/^mut\s+/, "");
        const type = raw.slice(colon + 1).trim();
        if (!paramName || INJECTED_TYPES.some((prefix) => type.startsWith(prefix))) return null;
        return camelCase(paramName);
      })
      .filter(Boolean);
    commands.set(name, params);
  }
  return commands;
}

/** Parse generated tauri-specta bindings command names and parameters. */
export function parseBindings(source) {
  const block = /export const commands = \{([\s\S]*?)\n\}\n\n\/\*\* user-defined events/.exec(source);
  if (!block) throw new Error("commands block not found in bindings.ts");
  const commands = new Map();
  const pattern = /async\s+(\w+)\s*\(([^)]*)\)\s*:\s*Promise</g;
  let match;
  while ((match = pattern.exec(block[1])) !== null) {
    const params = splitTopLevel(match[2])
      .map((raw) => raw.split(":")[0].trim())
      .filter(Boolean);
    commands.set(match[1], params);
  }
  return commands;
}

function walkTsFiles(dir) {
  const out = [];
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) out.push(...walkTsFiles(full));
    else if (/\.(ts|tsx)$/.test(entry) && !entry.endsWith("bindings.ts")) out.push(full);
  }
  return out;
}

function main() {
  const rustSource = readFileSync(rustLib, "utf8");
  const bindingsSource = readFileSync(bindingsPath, "utf8");
  const rustCommands = parseRustCommands(rustSource);
  const bindings = parseBindings(bindingsSource);
  const failures = [];

  for (const [name, params] of rustCommands) {
    const exportName = camelCase(name);
    if (params === null) {
      failures.push(`Rust command signature not found: ${name}`);
      continue;
    }
    if (!bindings.has(exportName)) {
      failures.push(`bindings.ts is missing ${exportName} (${name})`);
      continue;
    }
    const actual = bindings.get(exportName);
    if (JSON.stringify(actual) !== JSON.stringify(params)) {
      failures.push(
        `bindings.ts ${exportName} params [${actual.join(", ")}] != Rust [${params.join(", ")}]`,
      );
    }
  }
  for (const name of bindings.keys()) {
    if (![...rustCommands.keys()].map(camelCase).includes(name)) {
      failures.push(`bindings.ts has stale command ${name} not in collect_commands!`);
    }
  }
  for (const file of walkTsFiles(desktopSrc)) {
    const text = readFileSync(file, "utf8");
    if (/\binvoke\s*(?:<[^>]*>)?\s*\(/.test(text)) {
      failures.push(`ad-hoc invoke() bypass in ${relative(root, file)}; use typed commands`);
    }
  }

  if (failures.length) {
    for (const failure of failures) console.error(`BINDINGS_DRIFT_FAIL: ${failure}`);
    process.exit(1);
  }
  console.log(`BINDINGS_DRIFT_OK: ${rustCommands.size} commands match bindings.ts with typed parameters`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
