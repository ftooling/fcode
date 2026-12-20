// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Composer wiring: slash/mention menus, submit, attachments and queue rows.

import { slashCommands } from "./composer";
import { attachFiles } from "./inspector-and-admin";
import { $, renderChat, setInspector, toast } from "./shell-chrome";
import {
  attachImageFile,
  isSupportedImageMime,
  MAX_IMAGE_DIMENSION,
  MAX_IMAGES_PER_TURN,
  readNativeClipboardImage,
  type AddImageResult,
} from "./image-attachments";
import { isTauri } from "../api/client";
import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import {
  fuzzyMatchFiles,
  mentionToken,
  parseMentionPaths,
  renderHighlightedMention,
} from "../lib/mentions";
import { editQueuedPrompt, loadWorkspaceFiles, sendPrompt, sendQueuedNow, stopTurn } from "../state/actions";
import { removeQueuedPrompt, state } from "../state/store";
import { openFloatingSurface, type FloatingController } from "../ui/floating";

let slashIndex = 0;
let mentionIndex = 0;
let mentionLoading = false;
let slashFloat: FloatingController | null = null;
let mentionFloat: FloatingController | null = null;
let queuePreviewFloat: FloatingController | null = null;

const promptHistory: string[] = [];
let historyIndex = -1;
let historyDraft = "";

/** Surface explicit feedback for rejected/duplicate images (never silent). */
function handleImageResult(result: AddImageResult): void {
  if (result.ok) {
    renderChat();
    return;
  }
  if (result.reason === "too_many") {
    toast(t("composer.imageTooMany", { count: MAX_IMAGES_PER_TURN }));
  } else if (result.reason === "too_large") {
    toast(t("composer.imageTooLarge"));
  } else if (result.reason === "dimensions") {
    toast(t("composer.imageDimensions", { size: MAX_IMAGE_DIMENSION }));
  } else if (result.reason === "duplicate") {
    toast(t("composer.imageDuplicate"));
  } else {
    toast(t("composer.imageUnreadable"));
  }
}

function openQueuePreview(anchor: HTMLElement, id: string): void {
  const byId = state.queuedPrompts.find((entry) => entry.id === id);
  const byIndex = state.queuedPrompts[Number(id)];
  const text = byId?.text ?? byIndex?.text;
  if (text === undefined) return;
  let surface = document.querySelector<HTMLElement>("#queue-preview-popover");
  if (!surface) {
    surface = document.createElement("div");
    surface.id = "queue-preview-popover";
    surface.className = "queue-preview-popover";
    surface.setAttribute("role", "tooltip");
    document.body.appendChild(surface);
  }
  if (queuePreviewFloat?.isOpen && queuePreviewFloat.anchor === anchor) {
    queuePreviewFloat.close(false);
    return;
  }
  surface.textContent = text;
  surface.hidden = false;
  queuePreviewFloat = openFloatingSurface({
    anchor,
    surface,
    placement: "top-start",
    margin: 8,
    offset: 8,
    onClose: () => {
      surface!.hidden = true;
      queuePreviewFloat = null;
    },
  });
}

function positionMenu(anchor: HTMLTextAreaElement, menu: HTMLElement, existing: FloatingController | null): FloatingController {
  menu.hidden = false;
  if (existing?.isOpen) {
    existing.reposition();
    return existing;
  }
  return openFloatingSurface({ anchor, surface: menu, placement: "top-start", margin: 8, offset: 8, maxHeight: 300, onClose: () => { menu.hidden = true; } });
}

export function resetSlashIndex(): void {
  slashIndex = 0;
}

export function updateSlashMenu(): void {
  const prompt = document.querySelector<HTMLTextAreaElement>("#prompt");
  const menu = document.querySelector<HTMLElement>("#slash-menu");
  if (!prompt || !menu) return;
  if (!prompt.value.startsWith("/") || prompt.value.includes("\n")) {
    menu.hidden = true;
    resetSlashIndex();
    if (prompt.getAttribute("aria-controls") === "slash-menu") {
      prompt.setAttribute("aria-expanded", "false");
      prompt.removeAttribute("aria-activedescendant");
      prompt.removeAttribute("aria-controls");
    }
    return;
  }
  const needle = prompt.value.slice(1).toLowerCase();
  const matches = slashCommands(state.cwd).filter((command) => !needle || command.command.slice(1).startsWith(needle));
  slashIndex = Math.min(slashIndex, Math.max(0, matches.length - 1));
  menu.setAttribute("role", "listbox");
  menu.setAttribute("aria-label", t("composer.slashLabel"));
  menu.innerHTML = matches.map((command, index) => `<button type="button" role="option" id="slash-option-${index}" class="slash-item ${index === slashIndex ? "active" : ""}" aria-selected="${index === slashIndex}" data-command="${command.command}"><code>${command.command}</code><span>${escapeHtml(command.description)}</span></button>`).join("");
  if (matches.length === 0) {
    menu.hidden = true;
    slashFloat?.close(false);
    slashFloat = null;
    if (prompt.getAttribute("aria-controls") === "slash-menu") {
      prompt.setAttribute("aria-expanded", "false");
      prompt.removeAttribute("aria-activedescendant");
      prompt.removeAttribute("aria-controls");
    }
    return;
  }
  prompt.setAttribute("aria-expanded", "true");
  prompt.setAttribute("aria-controls", "slash-menu");
  prompt.setAttribute("aria-activedescendant", `slash-option-${slashIndex}`);
  slashFloat = positionMenu(prompt, menu, slashFloat);
}

/** Live preview chips for recognized `@path` mentions in the composer. */
export function updateMentionChips(prompt?: HTMLTextAreaElement | null): void {
  const input = prompt ?? document.querySelector<HTMLTextAreaElement>("#prompt");
  const chips = document.querySelector<HTMLElement>("#mention-chips");
  if (!input || !chips) return;
  const files = parseMentionPaths(input.value, state.workspaceFiles);
  if (files.length === 0) {
    chips.hidden = true;
    chips.innerHTML = "";
    return;
  }
  chips.hidden = false;
  chips.innerHTML = files
    .map(
      (path) =>
        `<span class="mention-chip" data-mention-chip="${escapeHtml(path)}"><span class="mention-chip-token">@${escapeHtml(path)}</span><button type="button" class="mention-chip-remove" data-mention-remove="${escapeHtml(path)}" aria-label="${escapeHtml(t("composer.mentionChipRemove", { path }))}" title="${escapeHtml(t("composer.mentionChipRemove", { path }))}">×</button></span>`,
    )
    .join("");
}

function mentionQueryAtCaret(prompt: HTMLTextAreaElement): string | null {
  const caret = prompt.selectionStart ?? prompt.value.length;
  const before = prompt.value.slice(0, caret);
  const match = /(?:^|\s)@((?:\\.|[^\s@])*)$/.exec(before);
  if (!match) return null;
  return (match[1] ?? "").replace(/\\(.)/g, "$1");
}

export function updateMentionMenu(): void {
  const prompt = document.querySelector<HTMLTextAreaElement>("#prompt");
  const menu = document.querySelector<HTMLElement>("#mention-menu");
  if (!prompt || !menu) return;
  const needle = mentionQueryAtCaret(prompt);
  if (needle === null) {
    menu.hidden = true;
    mentionIndex = 0;
    mentionFloat?.close(false);
    mentionFloat = null;
    if (prompt.getAttribute("aria-controls") === "mention-menu") {
      prompt.setAttribute("aria-expanded", "false");
      prompt.removeAttribute("aria-activedescendant");
      prompt.removeAttribute("aria-controls");
    }
    return;
  }
  if (state.workspaceFiles.length === 0 && !mentionLoading) {
    mentionLoading = true;
    void loadWorkspaceFiles().then(() => {
      mentionLoading = false;
      updateMentionMenu();
    });
  }
  const matches = fuzzyMatchFiles(state.workspaceFiles, needle, 100);
  mentionIndex = Math.min(mentionIndex, Math.max(0, matches.length - 1));
  if (matches.length === 0) {
    menu.innerHTML = `<div class="mention-empty">${escapeHtml(state.workspaceFiles.length === 0 ? t("composer.mentionLoading") : t("composer.mentionEmpty"))}</div>`;
  } else {
    menu.innerHTML = `<div class="mention-menu-head"><span>${escapeHtml(t("composer.mentionsTitle"))}</span><small>${escapeHtml(t("composer.mentionHint"))}</small></div>${matches
      .map(
        (match, index) =>
          `<button type="button" role="option" id="mention-option-${index}" class="slash-item mention-item ${index === mentionIndex ? "active" : ""}" aria-selected="${index === mentionIndex}" data-mention-file="${escapeHtml(match.file)}" data-file="${escapeHtml(match.file)}"><code>@${renderHighlightedMention(match.file, needle)}</code></button>`,
      )
      .join("")}`;
  }
  menu.setAttribute("role", "listbox");
  menu.setAttribute("aria-label", t("mention.label"));
  prompt.setAttribute("aria-expanded", "true");
  prompt.setAttribute("aria-controls", "mention-menu");
  if (matches.length > 0) prompt.setAttribute("aria-activedescendant", `mention-option-${mentionIndex}`);
  else prompt.removeAttribute("aria-activedescendant");
  mentionFloat = positionMenu(prompt, menu, mentionFloat);
}

export interface ComposerBindings {
  onCyclePermission: () => void;
}

export function bindComposerEvents({ onCyclePermission }: ComposerBindings): void {
  const prompt = $<HTMLTextAreaElement>("#prompt");
  const resetInput = () => {
    prompt.value = "";
    prompt.style.height = "auto";
    resetSlashIndex();
    mentionIndex = 0;
    updateSlashMenu();
    updateMentionMenu();
    updateMentionChips(prompt);
  };
  const submit = () => {
    const text = prompt.value;
    const clean = text.trim();
    if (clean) {
      promptHistory.push(clean);
      if (promptHistory.length > 100) promptHistory.shift();
    }
    historyIndex = -1;
    historyDraft = "";
    resetInput();
    void sendPrompt(text);
  };

  prompt.addEventListener("input", () => {
    if (historyIndex !== -1) {
      historyIndex = -1;
      historyDraft = "";
    }
    prompt.style.height = "auto";
    prompt.style.height = `${Math.min(prompt.scrollHeight, 180)}px`;
    updateSlashMenu();
    updateMentionMenu();
    updateMentionChips(prompt);
  });
  prompt.addEventListener("paste", (event) => {
    const clipboard = event.clipboardData;
    if (!clipboard) return;
    const items = Array.from(clipboard.items ?? []);
    const imageItems = items.filter(
      (item) => item.kind === "file" && isSupportedImageMime(item.type),
    );
    const text = clipboard.getData("text/plain");
    if (imageItems.length > 0) {
      if (!text) event.preventDefault();
      for (const item of imageItems) {
        const file = item.getAsFile();
        if (file) void attachImageFile(file).then(handleImageResult);
      }
      return;
    }
    if (!text && isTauri()) {
      event.preventDefault();
      void readNativeClipboardImage().then(handleImageResult);
    }
  });
  prompt.addEventListener("keydown", (event) => {
    const mentionMenu = $("#mention-menu");
    const slashMenu = $("#slash-menu");
    const openMenu = !mentionMenu.hidden ? mentionMenu : !slashMenu.hidden ? slashMenu : null;
    const isMention = openMenu === mentionMenu;
    if (openMenu && !event.isComposing) {
      const items = [...openMenu.querySelectorAll<HTMLElement>(".slash-item")];
      if ((event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Home" || event.key === "End") && items.length > 0) {
        event.preventDefault();
        const current = isMention ? mentionIndex : slashIndex;
        let next = current;
        if (event.key === "ArrowDown") next = (current + 1) % items.length;
        else if (event.key === "ArrowUp") next = (current - 1 + items.length) % items.length;
        else if (event.key === "Home") next = 0;
        else next = items.length - 1;
        if (isMention) mentionIndex = next;
        else slashIndex = next;
        items.forEach((item, index) => {
          const active = index === next;
          item.classList.toggle("active", active);
          item.setAttribute("aria-selected", String(active));
        });
        prompt.setAttribute(
          "aria-activedescendant",
          `${isMention ? "mention-option" : "slash-option"}-${next}`,
        );
        items[next]?.scrollIntoView({ block: "nearest" });
        return;
      }
      if ((event.key === "Enter" || event.key === "Tab") && items.length > 0) {
        event.preventDefault();
        const activeIndex = isMention ? mentionIndex : slashIndex;
        items[activeIndex]?.click();
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        slashFloat?.close(false);
        mentionFloat?.close(false);
        slashMenu.hidden = true;
        mentionMenu.hidden = true;
        prompt.setAttribute("aria-expanded", "false");
        prompt.removeAttribute("aria-activedescendant");
        prompt.removeAttribute("aria-controls");
        return;
      }
    }
    if (event.key === "Tab" && !event.isComposing) {
      event.preventDefault();
      event.stopPropagation();
      if (event.shiftKey) onCyclePermission();
      else setInspector(!$("#app").classList.contains("inspector-open"));
      return;
    }
    if (
      (event.key === "ArrowUp" || event.key === "ArrowDown") &&
      !event.isComposing &&
      !event.shiftKey &&
      !event.altKey &&
      !event.ctrlKey &&
      !event.metaKey &&
      !openMenu &&
      promptHistory.length > 0
    ) {
      if (event.key === "ArrowUp") {
        event.preventDefault();
        if (historyIndex === -1) {
          historyDraft = prompt.value;
          historyIndex = promptHistory.length - 1;
        } else if (historyIndex > 0) {
          historyIndex -= 1;
        }
        prompt.value = promptHistory[historyIndex] ?? "";
      } else if (historyIndex !== -1) {
        event.preventDefault();
        if (historyIndex < promptHistory.length - 1) {
          historyIndex += 1;
          prompt.value = promptHistory[historyIndex] ?? "";
        } else {
          historyIndex = -1;
          prompt.value = historyDraft;
        }
      }
      prompt.style.height = "auto";
      prompt.style.height = `${Math.min(prompt.scrollHeight, 180)}px`;
      updateSlashMenu();
      updateMentionMenu();
      updateMentionChips(prompt);
      return;
    }
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      submit();
    }
  });
  const refreshMenusAtCaret = () => {
    updateSlashMenu();
    updateMentionMenu();
  };
  prompt.addEventListener("keyup", (event) => {
    if (event.key === "ArrowLeft" || event.key === "ArrowRight" || event.key === "Home" || event.key === "End") {
      refreshMenusAtCaret();
    }
  });
  prompt.addEventListener("click", refreshMenusAtCaret);
  $("#send").addEventListener("click", submit);
  $("#slash-menu").addEventListener("click", (event) => {
    const command = (event.target as HTMLElement).closest<HTMLElement>("[data-command]")?.dataset.command;
    if (!command) return;
    prompt.value = `${command} `;
    prompt.focus();
    updateSlashMenu();
  });
  $("#mention-menu").addEventListener("click", (event) => {
    const file =
      (event.target as HTMLElement).closest<HTMLElement>("[data-mention-file]")?.dataset.mentionFile ??
      (event.target as HTMLElement).closest<HTMLElement>("[data-file]")?.dataset.file;
    if (!file) return;
    const caret = prompt.selectionStart ?? prompt.value.length;
    const before = prompt.value.slice(0, caret);
    const after = prompt.value.slice(caret);
    const replaced = before.replace(
      /(^|\s)@((?:\\.|[^\s@])*)$/,
      (_match, lead: string) => `${lead}${mentionToken(file)} `,
    );
    prompt.value = `${replaced}${after}`;
    const nextCaret = replaced.length;
    try {
      prompt.setSelectionRange(nextCaret, nextCaret);
    } catch {
      // Selection APIs are best-effort in headless contexts.
    }
    prompt.focus();
    mentionIndex = 0;
    prompt.dispatchEvent(new Event("input", { bubbles: true }));
  });
  $("#mention-chips").addEventListener("click", (event) => {
    const path = (event.target as HTMLElement).closest<HTMLElement>("[data-mention-remove]")?.dataset.mentionRemove;
    if (!path) return;
    const token = mentionToken(path);
    prompt.value = prompt.value
      .split(token)
      .join("")
      .replace(/[ \t]{2,}/g, " ")
      .replace(/^\s+/, "");
    prompt.focus();
    prompt.dispatchEvent(new Event("input", { bubbles: true }));
  });
  $("#attach-button").addEventListener("click", () => void attachFiles(renderChat));
  $("#attachments").addEventListener("click", (event) => {
    const index = (event.target as HTMLElement).closest<HTMLElement>("[data-attachment-remove], [data-remove-attachment]")?.dataset.attachmentRemove;
    if (index === undefined) return;
    state.attachments.splice(Number(index), 1);
    renderChat();
  });
  $("#stop-button").addEventListener("click", () => void stopTurn());
  const composerWrap = document.querySelector<HTMLElement>("#composer-wrap, .composer-wrap");
  if (composerWrap) {
    const hasImageFiles = (transfer: DataTransfer | null): boolean => {
      if (!transfer) return false;
      if (
        Array.from(transfer.items ?? []).some(
          (item) => item.kind === "file" && isSupportedImageMime(item.type),
        )
      ) {
        return true;
      }
      return Array.from(transfer.files ?? []).some((file) =>
        isSupportedImageMime(file.type),
      );
    };
    composerWrap.addEventListener("dragover", (event) => {
      if (!hasImageFiles(event.dataTransfer)) return;
      event.preventDefault();
      if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
      composerWrap.classList.add("drag-over");
    });
    composerWrap.addEventListener("dragleave", (event) => {
      const related = event.relatedTarget as Node | null;
      if (related && composerWrap.contains(related)) return;
      composerWrap.classList.remove("drag-over");
    });
    composerWrap.addEventListener("drop", (event) => {
      composerWrap.classList.remove("drag-over");
      const files = Array.from(event.dataTransfer?.files ?? []).filter((file) =>
        isSupportedImageMime(file.type),
      );
      if (files.length === 0) return;
      event.preventDefault();
      for (const file of files) void attachImageFile(file).then(handleImageResult);
    });
  }
  $("#queue-slot").addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const preview = target.closest<HTMLElement>("[data-queue-preview]");
    if (preview) {
      openQueuePreview(preview, preview.dataset.queuePreview ?? "");
      return;
    }
    const sendButton = target.closest<HTMLElement>(
      "[data-queue-send-now], [data-queue-promote]",
    );
    const sendNowId =
      sendButton?.dataset.queueSendNow ?? sendButton?.dataset.queuePromote;
    if (sendNowId) {
      void sendQueuedNow(sendNowId);
      return;
    }
    const edit = target.closest<HTMLElement>("[data-queue-edit]")?.dataset.queueEdit;
    if (edit) {
      editQueuedPrompt(edit);
      return;
    }
    const remove = target.closest<HTMLElement>("[data-queue-remove]")?.dataset.queueRemove;
    if (remove) {
      removeQueuedPrompt(remove);
      renderChat();
    }
  });
}
