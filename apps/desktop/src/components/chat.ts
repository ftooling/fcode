// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Chat transcript and diff parser components.

import { t } from "../i18n";
import { escapeHtml, markdown } from "../lib/format";
import type { DiffLineView, MessageView, ToolView } from "../state/types";
import { renderMascotAvatar } from "./mascot";

/** Read-only inspection tools whose consecutive calls collapse into one group. */
export const READ_INSPECTION_TOOLS = new Set([
  "read_file",
  "glob_files",
  "search",
  "list_dir",
  "git_status",
  "git_diff",
  "git_log",
]);

/** Parse unified edit_file/write_file tool output into structured diff lines. */
export function parseDiff(output: string): DiffLineView[] {
  return output
    .split("\n")
    .flatMap((line) => {
      const match = /^\s*([+-])\s+(?:(\d+)\s+\|\s?)?(.*)$/.exec(line);
      if (!match) return [];
      return [
        {
          marker: match[1],
          text: match[3],
          oldLine: match[1] === "-" ? Number(match[2]) : null,
          newLine: match[1] === "+" ? Number(match[2]) : null,
        },
      ];
    })
    .slice(0, 200);
}

/** Render a collapsible tool call card inside a chat message. */
export function renderToolCard(tool: ToolView): string {
  const status =
    tool.ok === undefined
      ? `<span class="tool-status run">${escapeHtml(t("status.thinking"))}</span>`
      : tool.ok
        ? `<span class="tool-status ok">${escapeHtml(t("chat.ok"))}</span>`
        : `<span class="tool-status fail">✗ ${escapeHtml(t("status.error"))}</span>`;
  return `<details class="tool-card">
    <summary><span class="tool-icon">⚙</span><span class="tool-name">${escapeHtml(tool.tool)}</span><span class="tool-target">${escapeHtml(tool.target)}</span>${status}</summary>
    <pre class="tool-output">${escapeHtml(tool.output || t("chat.waitingOutput"))}</pre>
  </details>`;
}

/** Render a run of consecutive read-only inspection calls as one collapsible group. */
export function renderToolGroup(tools: ToolView[]): string {
  const searches = tools.filter((tool) => tool.tool === "search").length;
  const files = tools.length - searches;
  const summary = t("chat.exploredSummary", { files, searches });
  return `<details class="tool-group"><summary><span class="tool-group-icon" aria-hidden="true">◎</span><span class="tool-group-summary">${escapeHtml(summary)}</span><span class="tool-group-count">${tools.length}</span></summary><div class="tool-group-items">${tools.map(renderToolCard).join("")}</div></details>`;
}

/**
 * Render a message's tool calls: consecutive read-inspection calls collapse
 * into a single `.tool-group`, everything else stays a compact `.tool-card`.
 * A lone inspection call renders as a plain card (nothing to collapse).
 */
export function renderToolsMarkup(tools: ToolView[]): string {
  let html = "";
  let i = 0;
  while (i < tools.length) {
    const tool = tools[i];
    if (!tool || !READ_INSPECTION_TOOLS.has(tool.tool)) {
      if (tool) html += renderToolCard(tool);
      i += 1;
      continue;
    }
    let j = i + 1;
    while (j < tools.length && tools[j] && READ_INSPECTION_TOOLS.has(tools[j].tool)) j += 1;
    const run = tools.slice(i, j);
    html += run.length > 1 ? renderToolGroup(run) : renderToolCard(run[0]);
    i = j;
  }
  return html;
}

/** Render a single conversation turn element with unified sprite-sheet mascot avatar. */
export function renderMessageElement(message: MessageView): HTMLElement {
  const wrapper = document.createElement("article");
  wrapper.className = `message ${message.role}`;
  const labels: Record<MessageView["role"], string> = {
    user: t("chat.roleYou"),
    assistant: "fcode",
    system: t("chat.roleSystem"),
    error: t("status.error").toLowerCase(),
  };
  const initials: Record<MessageView["role"], string> = {
    user: "›",
    assistant: "ƒ",
    system: "·",
    error: "!",
  };

  const head = document.createElement("div");
  head.className = "message-head";
  if (message.role === "assistant") {
    head.innerHTML = `${renderMascotAvatar("idle")}<span class="role">${escapeHtml(labels[message.role])}</span>`;
  } else {
    head.innerHTML = `<span class="avatar">${initials[message.role]}</span><span class="role">${escapeHtml(labels[message.role])}</span>`;
  }
  if (message.model) {
    head.insertAdjacentHTML("beforeend", `<span class="message-model">${escapeHtml(message.model)}</span>`);
  }
  if (message.usage) {
    head.insertAdjacentHTML("beforeend", `<span class="message-model">${escapeHtml(message.usage)}</span>`);
  }
  wrapper.appendChild(head);

  const body = document.createElement("div");
  body.className = "message-body";
  if (message.reasoning) {
    body.insertAdjacentHTML(
      "beforeend",
      `<details class="reasoning"><summary>${escapeHtml(t("model.selector.reasoning").toLowerCase())}</summary><div class="reasoning-body">${escapeHtml(message.reasoning)}</div></details>`,
    );
  }
  body.insertAdjacentHTML("beforeend", markdown(message.text));
  body.insertAdjacentHTML("beforeend", renderToolsMarkup(message.tools));
  wrapper.appendChild(body);
  return wrapper;
}

/** Render live streaming busy indicator at the end of chat. */
export function renderBusyRow(label?: string): HTMLElement {
  const busy = document.createElement("div");
  busy.className = "busy-row";
  busy.innerHTML = `<span class="spinner"></span><span>${escapeHtml(label || t("status.working"))} · ${escapeHtml(t("chat.streamingNote"))}</span>`;
  return busy;
}

export interface ChatInteractionOptions {
  onCopyCode?: () => void;
  onOpenArtifact?: (kind: string, code: string) => void;
}

async function copyTextToClipboard(text: string): Promise<boolean> {
  try {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fall through to the textarea fallback below.
  }
  try {
    if (typeof document === "undefined") return false;
    const textarea = document.createElement("textarea");
    textarea.value = text;
    textarea.setAttribute("readonly", "");
    textarea.style.position = "fixed";
    textarea.style.opacity = "0";
    document.body.appendChild(textarea);
    textarea.select();
    const ok = document.execCommand("copy");
    textarea.remove();
    return ok;
  } catch {
    return false;
  }
}

function flashCopied(button: HTMLElement): void {
  const original = button.textContent || "Copy";
  button.textContent = "Copied";
  setTimeout(() => {
    if (button.isConnected !== false) button.textContent = original;
  }, 1200);
}

/**
 * Delegate code-block button clicks inside a chat container: Copy buttons
 * (`[data-copy-code]`) copy their code and fire `onCopyCode`; Preview
 * buttons (`[data-open-artifact-lang]`) fire `onOpenArtifact(kind, code)`.
 * Returns an unsubscribe function that removes the listener.
 */
export function bindChatInteractions(
  container: HTMLElement,
  opts: ChatInteractionOptions = {},
): () => void {
  const handler = (event: Event): void => {
    const target = event.target as unknown as Element | null;
    if (!target || typeof target.closest !== "function") return;

    const copyButton = target.closest("[data-copy-code]") as HTMLElement | null;
    if (copyButton) {
      const code = copyButton.dataset?.copyCode ?? copyButton.getAttribute("data-copy-code") ?? "";
      void copyTextToClipboard(code);
      opts.onCopyCode?.();
      flashCopied(copyButton);
      return;
    }

    const previewButton = target.closest("[data-open-artifact-lang]") as HTMLElement | null;
    if (previewButton) {
      const kind =
        previewButton.dataset?.openArtifactLang ??
        previewButton.getAttribute("data-open-artifact-lang") ??
        "";
      const code =
        previewButton.dataset?.openArtifactCode ??
        previewButton.getAttribute("data-open-artifact-code") ??
        "";
      if (kind) opts.onOpenArtifact?.(kind, code);
    }
  };
  container.addEventListener("click", handler);
  return () => container.removeEventListener("click", handler);
}
