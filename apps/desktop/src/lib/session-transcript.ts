// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Pure Markdown transcript builder for session export.

import type { Json } from "./format";

export interface TranscriptMeta {
  title: string;
  sessionId: string;
  cwd: string;
  environment: string;
  branch: string;
  model: string;
}

function eventText(data: Record<string, unknown>, key: string): string {
  const value = data[key];
  return typeof value === "string" ? value : "";
}

/** Render a session journal as a clean Markdown document. */
export function buildTranscriptMarkdown(meta: TranscriptMeta, events: Json[]): string {
  const lines: string[] = [`# ${meta.title || "session"}`, ""];
  if (meta.sessionId) lines.push(`- Session: \`${meta.sessionId}\``);
  if (meta.environment) lines.push(`- Environment: ${meta.environment}`);
  if (meta.cwd) lines.push(`- Workspace: \`${meta.cwd}\`${meta.branch ? ` (${meta.branch})` : ""}`);
  if (meta.model) lines.push(`- Model: \`${meta.model}\``);
  if (meta.sessionId) lines.push(`- Resume: \`fcode --resume ${meta.sessionId}\``);
  lines.push("");

  for (const event of events) {
    const kind = (event as Json)?.kind as Json | undefined;
    const type = String(kind?.type ?? "");
    const data = (kind?.data ?? {}) as Record<string, unknown>;
    if (type === "user_message") {
      lines.push("## User", "", eventText(data, "text").trim(), "");
    } else if (type === "assistant_message") {
      lines.push("## fcode", "", eventText(data, "text").trim(), "");
    } else if (type === "tool_call_requested") {
      const tool = eventText(data, "tool") || "tool";
      const args = data.arguments && typeof data.arguments === "object"
        ? JSON.stringify(data.arguments)
        : "";
      lines.push(`- Tool \`${tool}\` ${args}`.trimEnd());
    } else if (type === "tool_call_completed") {
      const ok = data.ok === true ? "ok" : "error";
      const output = eventText(data, "output").trim();
      lines.push(`  - ${ok}${output ? `: ${output.slice(0, 400).replace(/\n/g, " ")}` : ""}`);
    } else if (type === "error") {
      const error = (data.error ?? {}) as Record<string, unknown>;
      lines.push("## Error", "", eventText(error, "message") || "agent error", "");
    }
  }
  return `${lines.join("\n").trim()}\n`;
}
