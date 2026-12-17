// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Composer wiring: slash/mention menus, submit, attachments and queue rows.

import { slashCommands } from "./composer";
import { attachFiles } from "./inspector-and-admin";
import { $, renderChat, setInspector } from "./shell-chrome";
import { escapeHtml } from "../lib/format";
import { sendPrompt, stopTurn } from "../state/actions";
import { removeQueuedPrompt, state } from "../state/store";
import { openFloatingSurface, type FloatingController } from "../ui/floating";

let slashIndex = 0;
let slashFloat: FloatingController | null = null;
let mentionFloat: FloatingController | null = null;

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
    resetInput();
    void sendPrompt(text);
  };

  prompt.addEventListener("input", () => {
    prompt.style.height = "auto";
    prompt.style.height = `${Math.min(prompt.scrollHeight, 180)}px`;
    updateSlashMenu();
    updateMentionMenu();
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
  $("#queue-slot").addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const promote = target.closest<HTMLElement>("[data-queue-promote]")?.dataset.queuePromote;
    const remove = target.closest<HTMLElement>("[data-queue-remove]")?.dataset.queueRemove;
    if (promote) {
      const found = state.queuedPrompts.find((item) => item.id === promote);
      if (found) {
        found.kind = "steer";
        state.queuedPrompts = [found, ...state.queuedPrompts.filter((item) => item.id !== promote)];
        renderChat();
      }
    } else if (remove) {
      removeQueuedPrompt(remove);
      renderChat();
    }
  });
}
