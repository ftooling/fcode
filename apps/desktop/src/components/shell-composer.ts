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
import { editQueuedPrompt, sendPrompt, sendQueuedNow, stopTurn } from "../state/actions";
import { removeQueuedPrompt, state } from "../state/store";
import { openFloatingSurface, type FloatingController } from "../ui/floating";

let slashIndex = 0;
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
  return openFloatingSurface({ anchor, surface: menu, placement: "top-start", margin: 8, offset: 8, onClose: () => { menu.hidden = true; } });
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
    return;
  }
  const needle = prompt.value.slice(1).toLowerCase();
  const matches = slashCommands(state.cwd).filter((command) => !needle || command.command.slice(1).startsWith(needle));
  slashIndex = Math.min(slashIndex, Math.max(0, matches.length - 1));
  menu.innerHTML = matches.map((command, index) => `<button class="slash-item ${index === slashIndex ? "active" : ""}" data-command="${command.command}"><code>${command.command}</code><span>${escapeHtml(command.description)}</span></button>`).join("");
  if (matches.length === 0) {
    menu.hidden = true;
    slashFloat?.close(false);
    slashFloat = null;
    return;
  }
  slashFloat = positionMenu(prompt, menu, slashFloat);
}

export function updateMentionMenu(): void {
  const prompt = document.querySelector<HTMLTextAreaElement>("#prompt");
  const menu = document.querySelector<HTMLElement>("#mention-menu");
  if (!prompt || !menu) return;
  const match = /@([\w./-]*)$/.exec(prompt.value);
  if (!match) { menu.hidden = true; mentionFloat?.close(false); mentionFloat = null; return; }
  const needle = match[1].toLowerCase();
  const files = ((state.extensions?.files as string[] | undefined) ?? ["README.md", "Cargo.toml", "justfile"])
    .filter((file) => file.toLowerCase().includes(needle))
    .slice(0, 8);
  menu.innerHTML = files.map((file, index) => `<button class="slash-item ${index === 0 ? "active" : ""}" data-file="${escapeHtml(file)}"><code>@${escapeHtml(file)}</code></button>`).join("");
  if (files.length === 0) {
    menu.hidden = true;
    mentionFloat?.close(false);
    mentionFloat = null;
    return;
  }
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
    updateSlashMenu();
    updateMentionMenu();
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
    const openMenu = !$("#slash-menu").hidden ? $("#slash-menu") : !$("#mention-menu").hidden ? $("#mention-menu") : null;
    if (openMenu && !event.isComposing) {
      const items = [...openMenu.querySelectorAll<HTMLElement>(".slash-item")];
      if ((event.key === "ArrowDown" || event.key === "ArrowUp") && items.length > 0) {
        event.preventDefault();
        slashIndex = event.key === "ArrowDown" ? (slashIndex + 1) % items.length : (slashIndex - 1 + items.length) % items.length;
        items.forEach((item, index) => item.classList.toggle("active", index === slashIndex));
        return;
      }
      if (event.key === "Enter" && items.length > 0) { event.preventDefault(); items[slashIndex]?.click(); return; }
      if (event.key === "Escape") { event.preventDefault(); slashFloat?.close(false); mentionFloat?.close(false); $("#slash-menu").hidden = true; $("#mention-menu").hidden = true; return; }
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
      return;
    }
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      submit();
    }
  });
  $("#send").addEventListener("click", submit);
  $("#slash-menu").addEventListener("click", (event) => {
    const command = (event.target as HTMLElement).closest<HTMLElement>("[data-command]")?.dataset.command;
    if (!command) return;
    prompt.value = `${command} `;
    prompt.focus();
    updateSlashMenu();
  });
  $("#mention-menu").addEventListener("click", (event) => {
    const file = (event.target as HTMLElement).closest<HTMLElement>("[data-file]")?.dataset.file;
    if (!file) return;
    prompt.value = prompt.value.replace(/@([\w./-]*)$/, `@${file} `);
    prompt.focus();
    updateMentionMenu();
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
