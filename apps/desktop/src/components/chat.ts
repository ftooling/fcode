// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Chat transcript and diff parser components.

import { t } from "../i18n";
import { escapeHtml, markdown } from "../lib/format";
import type { DiffLineView, MessageImageView, MessageView, ToolView } from "../state/types";
import { renderMascotAvatar } from "./mascot";
import { reportErrorButtonMarkup } from "./error-report";

/**
 * Persistent disclosure state keyed by stable group/card ids. Native
 * `<details>` `open` attributes are derived from these sets on every render,
 * never read back from the DOM, so SSE updates cannot collapse a group the
 * user just opened.
 */
export const expandedToolGroups = new Set<string>();
export const expandedToolCards = new Set<string>();

/** Clear disclosure state on session switches/new drafts. */
export function resetChatViewState(): void {
  expandedToolGroups.clear();
  expandedToolCards.clear();
}

/** Persist one tool group's open state from a native toggle event. */
export function setToolGroupOpen(key: string, open: boolean): void {
  if (!key) return;
  if (open) expandedToolGroups.add(key);
  else expandedToolGroups.delete(key);
}

/** Persist one tool card's open state from a native toggle event. */
export function setToolCardOpen(key: string, open: boolean): void {
  if (!key) return;
  if (open) expandedToolCards.add(key);
  else expandedToolCards.delete(key);
}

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

/** Semantic tool buckets used by the smart transcript grouping. */
export type ToolCategory = "explore" | "skill" | "web" | "command" | "edit" | "other";

const TOOL_CATEGORIES: Record<string, Exclude<ToolCategory, "other">> = {
  read_file: "explore",
  glob_files: "explore",
  search: "explore",
  list_dir: "explore",
  git_status: "explore",
  git_diff: "explore",
  git_log: "explore",
  skill: "skill",
  web_fetch: "web",
  docs_lookup: "web",
  run_command: "command",
  project_diagnostics: "command",
  edit_file: "edit",
  write_file: "edit",
  delete_file: "edit",
};

const TOOL_GROUP_ICONS: Record<ToolCategory, string> = {
  explore: "◎",
  skill: "✦",
  web: "◈",
  command: "▸",
  edit: "✎",
  other: "⚙",
};

/** Classify a tool name into a semantic bucket (`other` for unknown tools). */
export function toolCategory(tool: string): ToolCategory {
  return TOOL_CATEGORIES[tool] ?? "other";
}

/**
 * Grouping key for consecutive calls. Named categories collapse together;
 * unknown tools only collapse with the same tool name.
 */
export function toolGroupKey(tool: string): string {
  const category = toolCategory(tool);
  return category === "other" ? `other:${tool}` : category;
}

/** Human summary for one collapsed tool group. */
export function toolGroupSummary(tools: ToolView[]): string {
  const category = toolCategory(tools[0]?.tool ?? "");
  switch (category) {
    case "explore": {
      const searches = tools.filter((tool) => tool.tool === "search").length;
      return t("chat.exploredSummary", { files: tools.length - searches, searches });
    }
    case "skill":
      return t("chat.loadedSkillsSummary", {
        count: tools.filter((tool) => tool.ok === true).length,
      });
    case "web":
      return t("chat.fetchedSummary", { count: tools.length });
    case "command":
      return t("chat.ranCommandsSummary", { count: tools.length });
    case "edit":
      return t("chat.editedSummary", { count: tools.length });
    default:
      return t("chat.calledToolSummary", {
        tool: tools[0]?.tool ?? "tool",
        count: tools.length,
      });
  }
}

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

/** Stable key for one tool group inside a message. */
export function toolGroupKeyFor(keyPrefix: string, tools: ToolView[], index: number): string {
  const first = tools[0];
  return `${keyPrefix}:group:${index}:${toolGroupKey(first?.tool ?? "")}:${first?.callId || first?.tool || "0"}`;
}

/** Render a collapsible tool call card inside a chat message. */
export function renderToolCard(tool: ToolView, keyPrefix = ""): string {
  const cardKey = keyPrefix ? `${keyPrefix}:card:${tool.callId || `${tool.tool}:${tool.target}`}` : "";
  const open = cardKey && expandedToolCards.has(cardKey) ? " open" : "";
  const keyAttr = cardKey ? ` data-tool-card-key="${escapeHtml(cardKey)}"` : "";
  const status =
    tool.ok === undefined
      ? `<span class="tool-status run">${escapeHtml(t("status.thinking"))}</span>`
      : tool.ok
        ? `<span class="tool-status ok">${escapeHtml(t("chat.ok"))}</span>`
        : `<span class="tool-status fail">✗ ${escapeHtml(t("status.error"))}</span>`;
  return `<details class="tool-card"${keyAttr}${open}>
    <summary><span class="tool-icon">⚙</span><span class="tool-name">${escapeHtml(tool.tool)}</span><span class="tool-target">${escapeHtml(tool.target)}</span>${status}</summary>
    <pre class="tool-output" data-scrollable="1">${escapeHtml(tool.output || t("chat.waitingOutput"))}</pre>
  </details>`;
}

/**
 * Render a run of consecutive same-category calls as one collapsible group.
 * Surfaces an error pill when any call failed and a pending dot while any
 * call is still running; expanding reveals each full `.tool-card`.
 * `open` is derived from the persistent disclosure set, not the DOM.
 */
export function renderToolGroup(tools: ToolView[], groupKey = "", keyPrefix = ""): string {
  const category = toolCategory(tools[0]?.tool ?? "");
  const summary = toolGroupSummary(tools);
  const errors = tools.filter((tool) => tool.ok === false).length;
  const pending = tools.some((tool) => tool.ok === undefined);
  const errorPill = errors > 0
    ? `<span class="tool-group-error">${escapeHtml(t("chat.groupError", { count: errors }))}</span>`
    : "";
  const pendingDot = pending
    ? `<span class="tool-group-pending" role="status" aria-label="${escapeHtml(t("chat.groupPending"))}"></span>`
    : "";
  const open = groupKey && expandedToolGroups.has(groupKey) ? " open" : "";
  const keyAttr = groupKey ? ` data-tool-group-key="${escapeHtml(groupKey)}"` : "";
  return `<details class="tool-group"${keyAttr}${open}><summary><span class="tool-group-icon" aria-hidden="true">${TOOL_GROUP_ICONS[category]}</span><span class="tool-group-summary">${escapeHtml(summary)}</span>${errorPill}${pendingDot}<span class="tool-group-count">${tools.length}</span></summary><div class="tool-group-items">${tools.map((tool) => renderToolCard(tool, keyPrefix)).join("")}</div></details>`;
}

/**
 * Render a message's tool calls: consecutive calls sharing a semantic
 * category (or the same unknown tool name) collapse into one `.tool-group`,
 * everything else stays a compact `.tool-card`. A lone call stays a card.
 */
export function renderToolsMarkup(tools: ToolView[], keyPrefix = ""): string {
  let html = "";
  let i = 0;
  while (i < tools.length) {
    const tool = tools[i];
    if (!tool) {
      i += 1;
      continue;
    }
    const key = toolGroupKey(tool.tool);
    let j = i + 1;
    while (j < tools.length && tools[j] && toolGroupKey(tools[j]!.tool) === key) j += 1;
    const run = tools.slice(i, j);
    html += run.length > 1
      ? renderToolGroup(run, toolGroupKeyFor(keyPrefix, run, i), keyPrefix ? `${keyPrefix}:g${i}` : "")
      : renderToolCard(tool, keyPrefix ? `${keyPrefix}:c${i}` : "");
    i = j;
  }
  return html;
}

/** Resolve a displayable preview source for one message image. */
export function messageImageSource(image: MessageImageView): string {
  if (image.src && /^(?:data:image\/|blob:|https?:\/\/)/i.test(image.src)) return image.src;
  if (image.dataBase64) {
    const mime = image.mimeType && image.mimeType.startsWith("image/") ? image.mimeType : "image/png";
    return `data:${mime};base64,${image.dataBase64}`;
  }
  return "";
}

/** Render message image thumbnails that open the shared lightbox on click. */
export function renderMessageImages(images: MessageImageView[] | undefined): string {
  if (!images || images.length === 0) return "";
  const thumbs = images
    .map((image, index) => {
      const src = messageImageSource(image);
      if (!src) return "";
      const label = image.name || `image-${index + 1}`;
      return `<button type="button" class="message-image-button" data-image-preview="1" title="${escapeHtml(label)}" aria-label="${escapeHtml(t("chat.previewImage", { name: label }))}"><img class="message-image-thumb" src="${escapeHtml(src)}" alt="${escapeHtml(label)}" loading="lazy"></button>`;
    })
    .join("");
  if (!thumbs) return "";
  return `<div class="message-images">${thumbs}</div>`;
}

/** Hover action strip for a message: Copy for all, Edit & resend for user prompts. */
export function messageActionsMarkup(message: MessageView): string {
  if (!message.text.trim()) return "";
  const copyLabel = escapeHtml(t("chat.copyMessage"));
  const copyButton = `<button type="button" class="message-action" data-copy-message="${escapeHtml(message.text)}" title="${copyLabel}" aria-label="${copyLabel}">${copyLabel}</button>`;
  if (message.role === "user") {
    const editLabel = escapeHtml(t("chat.editResend"));
    return `<div class="message-actions">${copyButton}<button type="button" class="message-action" data-edit-resend="${escapeHtml(message.text)}" title="${editLabel}" aria-label="${editLabel}">${editLabel}</button></div>`;
  }
  if (message.role === "assistant") {
    return `<div class="message-actions">${copyButton}</div>`;
  }
  return "";
}

/** Render a single conversation turn element with unified sprite-sheet mascot avatar. */
export function renderMessageElement(message: MessageView, messageKey = ""): HTMLElement {
  const wrapper = document.createElement("article");
  wrapper.className = `message ${message.role}${message.streaming ? " streaming" : ""}`;
  if (messageKey) wrapper.dataset.messageKey = messageKey;
  const labels: Record<MessageView["role"], string> = {
    user: t("chat.roleYou"),
    assistant: "fcode",
    system: t("chat.roleSystem"),
    error: t("status.error").toLowerCase(),
    paused: t("chat.pausedRole"),
  };
  const initials: Record<MessageView["role"], string> = {
    user: "›",
    assistant: "ƒ",
    system: "·",
    error: "!",
    paused: "⏸",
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
  const actions = messageActionsMarkup(message);
  if (actions) head.insertAdjacentHTML("beforeend", actions);
  wrapper.appendChild(head);

  const body = document.createElement("div");
  body.className = "message-body";
  if (message.role === "error") {
    const details = message.details
      ? `<details class="error-details"><summary>${escapeHtml(t("chat.errorDetails"))}</summary><pre>${escapeHtml(message.details)}</pre></details>`
      : "";
    const retry = message.errorCode !== "session_busy"
      ? `<button type="button" class="ghost-button small" data-action="retry-last-prompt">${escapeHtml(t("common.retry"))}</button>`
      : "";
    const report = reportErrorButtonMarkup({
      code: message.errorCode,
      message: message.text,
      details: message.details,
    });
    body.innerHTML = `<div class="error-card" role="alert">
      <strong class="error-card-title">${escapeHtml(t("chat.errorTitle"))}</strong>
      <p class="error-card-message">${escapeHtml(message.text || t("error.generic"))}</p>
      ${details}
      <div class="error-card-actions">${report}${retry}</div>
    </div>`;
    wrapper.appendChild(body);
    return wrapper;
  }
  if (message.role === "paused") {
    const limit = Number(message.stepLimit ?? 0);
    body.innerHTML = `<div class="pause-card" role="status">
      <strong class="pause-card-title">${escapeHtml(t("chat.pausedTitle"))}</strong>
      <p class="pause-card-message">${escapeHtml(t("chat.pausedBody", { limit }))}</p>
      <div class="pause-card-actions"><button type="button" class="primary-button small" data-action="continue-turn">${escapeHtml(t("chat.continue"))}</button></div>
    </div>`;
    wrapper.appendChild(body);
    return wrapper;
  }
  if (message.reasoning) {
    body.insertAdjacentHTML(
      "beforeend",
      `<details class="reasoning"><summary>${escapeHtml(t("model.selector.reasoning").toLowerCase())}</summary><div class="reasoning-body">${escapeHtml(message.reasoning)}</div></details>`,
    );
  }
  body.insertAdjacentHTML("beforeend", markdown(message.text));
  const images = renderMessageImages(message.images);
  if (images) body.insertAdjacentHTML("beforeend", images);
  body.insertAdjacentHTML("beforeend", renderToolsMarkup(message.tools, messageKey));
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
  onCopyMessage?: (text: string) => void;
  onEditResend?: (text: string) => void;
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
  const original = button.dataset?.label ?? button.textContent ?? "Copy";
  if (button.dataset) button.dataset.label = original;
  button.textContent = t("chat.copied");
  setTimeout(() => {
    if (button.isConnected !== false) button.textContent = original;
  }, 1200);
}

/** Fill the composer with a user message for editing and resending. */
export function loadIntoComposer(text: string): void {
  if (typeof document === "undefined" || typeof document.querySelector !== "function") return;
  const prompt = document.querySelector<HTMLTextAreaElement>("#prompt");
  if (!prompt) return;
  prompt.value = text;
  prompt.focus();
  prompt.dispatchEvent(new Event("input", { bubbles: true }));
}

/**
 * Delegate interactive button clicks inside a chat container: Copy buttons
 * (`[data-copy-code]`) copy their code and fire `onCopyCode`; Preview
 * buttons (`[data-open-artifact-lang]`) fire `onOpenArtifact(kind, code)`;
 * message actions copy raw Markdown (`[data-copy-message]`) or load a user
 * prompt back into `#prompt` for editing (`[data-edit-resend]`).
 * Returns an unsubscribe function that removes the listener.
 */
export function bindChatInteractions(
  container: HTMLElement,
  opts: ChatInteractionOptions = {},
): () => void {
  const handler = (event: Event): void => {
    const target = event.target as unknown as Element | null;
    if (!target || typeof target.closest !== "function") return;

    const messageButton = target.closest("[data-copy-message]") as HTMLElement | null;
    if (messageButton) {
      const text =
        messageButton.dataset?.copyMessage ??
        messageButton.getAttribute("data-copy-message") ??
        "";
      void copyTextToClipboard(text);
      opts.onCopyMessage?.(text);
      flashCopied(messageButton);
      return;
    }

    const editButton = target.closest("[data-edit-resend]") as HTMLElement | null;
    if (editButton) {
      const text =
        editButton.dataset?.editResend ?? editButton.getAttribute("data-edit-resend") ?? "";
      if (opts.onEditResend) opts.onEditResend(text);
      else loadIntoComposer(text);
      return;
    }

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
