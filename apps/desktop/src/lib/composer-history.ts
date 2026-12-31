// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared composer prompt history so recovered drafts can be recalled later.

const MAX_PROMPT_HISTORY = 100;

export const promptHistory: string[] = [];

export function pushPromptHistory(text: string): void {
  const clean = String(text ?? "").trim();
  if (!clean) return;
  promptHistory.push(clean);
  if (promptHistory.length > MAX_PROMPT_HISTORY) promptHistory.shift();
}
