// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Delegated native-feeling context menus for projects, sessions, chat
//! messages/selection, and native text-editing controls.

import {
  isTauri,
  openProjectFolder,
  openProjectTerminal,
} from "../api/client";
import { t } from "../i18n";
import { state } from "../state/store";
import {
  deleteSession,
  exportSessionTranscript,
  forkSession,
  openWorkspace,
  refreshProject,
  removeProjectFromWorkspaceList,
} from "../state/actions";
import { newDraft } from "../state/actions-session";
import { loadIntoComposer } from "./chat";
import { toast } from "./shell-chrome";
import { showConfirmModal } from "./modals";
import { openContextMenu, type ContextMenuItem } from "../ui/context-menu";
import { isEditableTarget } from "../ui/webview-lockdown";

export interface ContextMenuBindings {
  openRenameSessionDialog: (sessionId?: string) => void;
}

let bindings: ContextMenuBindings = {
  openRenameSessionDialog: () => {},
};

/** Open the project menu anchored to a button (⋯) or pointer coordinates. */
export function openProjectContextMenu(path: string, anchor?: HTMLElement | null): void {
  const rect = anchor?.getBoundingClientRect();
  projectMenu(path, rect ? rect.left : 12, rect ? rect.bottom + 2 : 12, anchor);
}

/** Open the session menu anchored to a button (⋯) or pointer coordinates. */
export function openSessionContextMenu(sessionId: string, anchor?: HTMLElement | null): void {
  const rect = anchor?.getBoundingClientRect();
  sessionMenu(sessionId, rect ? rect.left : 12, rect ? rect.bottom + 2 : 12, anchor);
}

async function copyText(text: string): Promise<boolean> {
  try {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fallback below.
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

function insertIntoEditable(target: HTMLElement, text: string): void {
  if (target instanceof HTMLTextAreaElement || target instanceof HTMLInputElement) {
    const start = target.selectionStart ?? target.value.length;
    const end = target.selectionEnd ?? target.value.length;
    target.setRangeText(text, start, end, "end");
    target.dispatchEvent(new Event("input", { bubbles: true }));
    target.focus();
    return;
  }
  if (target.isContentEditable) {
    const selection = window.getSelection();
    if (selection && selection.rangeCount > 0) {
      const range = selection.getRangeAt(0);
      if (target.contains(range.commonAncestorContainer)) {
        range.deleteContents();
        range.insertNode(document.createTextNode(text));
        range.collapse(false);
        selection.removeAllRanges();
        selection.addRange(range);
        target.dispatchEvent(new Event("input", { bubbles: true }));
        return;
      }
    }
    target.textContent = `${target.textContent ?? ""}${text}`;
    target.dispatchEvent(new Event("input", { bubbles: true }));
  }
}

function selectedEditableText(element: HTMLElement): string {
  if (element instanceof HTMLTextAreaElement || element instanceof HTMLInputElement) {
    const start = element.selectionStart ?? 0;
    const end = element.selectionEnd ?? 0;
    return element.value.slice(start, end);
  }
  return window.getSelection()?.toString() ?? "";
}

function editableMenu(target: HTMLElement, x: number, y: number): void {
  const editable = target.closest<HTMLElement>("input, textarea, [contenteditable]") ?? target;
  const selection = selectedEditableText(editable);
  const items: ContextMenuItem[] = [
    {
      id: "cut",
      label: t("contextMenu.cut"),
      icon: "✂",
      shortcut: "Ctrl+X",
      disabled: !selection,
      onSelect: () => {
        void copyText(selection).then((ok) => {
          if (!ok) return;
          if (editable instanceof HTMLTextAreaElement || editable instanceof HTMLInputElement) {
            const start = editable.selectionStart ?? 0;
            const end = editable.selectionEnd ?? 0;
            editable.setRangeText("", start, end, "end");
            editable.dispatchEvent(new Event("input", { bubbles: true }));
          } else if (document.execCommand) {
            document.execCommand("delete");
          }
        });
      },
    },
    {
      id: "copy",
      label: t("contextMenu.copy"),
      icon: "⎘",
      shortcut: "Ctrl+C",
      disabled: !selection,
      onSelect: () => void copyText(selection),
    },
    {
      id: "paste",
      label: t("contextMenu.paste"),
      icon: "⎗",
      shortcut: "Ctrl+V",
      onSelect: async () => {
        try {
          const text = await navigator.clipboard?.readText?.();
          if (typeof text === "string") {
            insertIntoEditable(editable, text);
            return;
          }
        } catch {
          // Permissions or headless contexts may reject readText.
        }
        try {
          if (document.execCommand) document.execCommand("paste");
        } catch {
          // Best-effort only.
        }
      },
    },
    { id: "sep", label: "", separator: true },
    {
      id: "select-all",
      label: t("contextMenu.selectAll"),
      icon: "▭",
      shortcut: "Ctrl+A",
      onSelect: () => {
        if (editable instanceof HTMLTextAreaElement || editable instanceof HTMLInputElement) {
          editable.focus();
          editable.select();
        } else {
          const range = document.createRange();
          range.selectNodeContents(editable);
          const selection = window.getSelection();
          selection?.removeAllRanges();
          selection?.addRange(range);
        }
      },
    },
  ];
  openContextMenu({ x, y, items, label: t("contextMenu.label"), anchor: editable });
}

function projectMenu(path: string, x: number, y: number, anchor?: HTMLElement | null): void {
  const projectName = path.split(/[\\/]/).filter(Boolean).pop() ?? path;
  const items: ContextMenuItem[] = [
    {
      id: "new-session",
      label: t("project.newSession"),
      icon: "＋",
      onSelect: async () => {
        if (path && path !== state.cwd) await openWorkspace(path);
        else newDraft();
      },
    },
    {
      id: "open-folder",
      label: t("project.openFolder"),
      icon: "▸",
      onSelect: async () => {
        try {
          if (isTauri()) {
            const opened = await openProjectFolder(path);
            toast(t("project.opened", { path: opened || path }));
          } else {
            toast(t("project.opened", { path }));
          }
        } catch (error) {
          toast(t("project.folderFailed", { error: String(error) }));
        }
      },
    },
    {
      id: "open-terminal",
      label: t("project.openTerminal"),
      icon: "›_",
      onSelect: async () => {
        try {
          if (isTauri()) {
            const opened = await openProjectTerminal(path);
            toast(t("project.opened", { path: opened || path }));
          } else {
            toast(t("project.opened", { path }));
          }
        } catch (error) {
          toast(t("project.terminalFailed", { error: String(error) }));
        }
      },
    },
    {
      id: "copy-path",
      label: t("project.copyPath"),
      icon: "⎘",
      onSelect: () => void copyText(path).then((ok) => { if (ok) toast(t("project.copiedPath")); }),
    },
    {
      id: "switch-environment",
      label: t("project.switchEnvironment"),
      icon: "◎",
      onSelect: () => {
        document.querySelector<HTMLElement>("#environment-pill-sidebar")?.click();
      },
    },
    {
      id: "inspect-repos",
      label: t("project.inspectRepos"),
      icon: "⑂",
      onSelect: () => {
        document.querySelector<HTMLElement>("#branch")?.click();
      },
    },
    {
      id: "refresh",
      label: t("project.refresh"),
      icon: "⟳",
      onSelect: () => void refreshProject(path),
    },
    { id: "sep", label: "", separator: true },
    {
      id: "remove-from-list",
      label: t("project.removeFromList"),
      icon: "×",
      danger: true,
      onSelect: () => removeProjectFromWorkspaceList(path),
    },
  ];
  openContextMenu({
    x,
    y,
    items,
    label: `${t("project.menu")} · ${projectName}`,
    anchor: anchor ?? null,
  });
}

function sessionMenu(sessionId: string, x: number, y: number, anchor?: HTMLElement | null): void {
  const row = state.sessions.find((item) => item.id === sessionId);
  const items: ContextMenuItem[] = [
    {
      id: "rename",
      label: t("session.renameTitle"),
      icon: "✎",
      shortcut: "F2",
      onSelect: () => bindings.openRenameSessionDialog(sessionId),
    },
    {
      id: "fork",
      label: t("session.fork"),
      icon: "⧉",
      onSelect: () => void forkSession(sessionId),
    },
    {
      id: "copy-id",
      label: t("session.copyId"),
      icon: "⎘",
      onSelect: () => void copyText(sessionId).then((ok) => { if (ok) toast(t("toast.copied")); }),
    },
    {
      id: "copy-resume",
      label: t("session.copyResume"),
      icon: "⌘",
      onSelect: () => void copyText(`fcode --resume ${sessionId}`).then((ok) => { if (ok) toast(t("toast.copied")); }),
    },
    {
      id: "export",
      label: t("session.exportMarkdown"),
      icon: "⇩",
      onSelect: () => void exportSessionTranscript(sessionId),
    },
    { id: "sep", label: "", separator: true },
    {
      id: "delete",
      label: t("session.delete"),
      icon: "×",
      danger: true,
      onSelect: () => {
        const title = row?.title || t("chrome.newSessionLower");
        showConfirmModal({
          title: t("session.deleteConfirmTitle"),
          message: t("session.deleteConfirmMessage", { title }),
          confirmLabel: t("session.delete"),
          onConfirm: async () => { await deleteSession(sessionId); },
        });
      },
    },
  ];
  openContextMenu({
    x,
    y,
    items,
    label: t("session.menu"),
    anchor: anchor ?? null,
  });
}

function codeTextNear(target: HTMLElement): string {
  const code = target.closest<HTMLElement>("pre code, code");
  if (code && (code.closest("pre, .code-block, .tool-output"))) {
    return code.closest("pre")?.textContent ?? code.textContent ?? "";
  }
  const pre = target.closest<HTMLElement>("pre");
  return pre?.textContent ?? "";
}

function messageMenu(target: HTMLElement, x: number, y: number, anchor?: HTMLElement | null): void {
  const messageEl = target.closest<HTMLElement>(".message");
  const key = messageEl?.dataset.messageKey ?? "";
  const match = /^message:(\d+)$/.exec(key);
  const index = match ? Number(match[1]) : -1;
  const message = index >= 0 ? state.messages[index] : undefined;
  const messageText = message?.text ?? "";
  const code = codeTextNear(target);
  const items: ContextMenuItem[] = [
    {
      id: "copy-message",
      label: t("contextMenu.copyMessage"),
      icon: "⎘",
      disabled: !messageText.trim(),
      onSelect: () => void copyText(messageText).then((ok) => { if (ok) toast(t("chat.copied")); }),
    },
  ];
  if (code.trim()) {
    items.push({
      id: "copy-code",
      label: t("contextMenu.copyCode"),
      icon: "⌘",
      onSelect: () => void copyText(code.trim()).then((ok) => { if (ok) toast(t("chat.copied")); }),
    });
  }
  if (message?.role === "user") {
    items.push({
      id: "edit-resend",
      label: t("chat.editResend"),
      icon: "✎",
      onSelect: () => loadIntoComposer(message.text),
    });
  }
  if (state.session) {
    items.push(
      { id: "sep", label: "", separator: true },
      {
        id: "fork-here",
        label: t("chat.forkFromHere"),
        icon: "⧉",
        onSelect: () => void forkSession(state.session ?? undefined),
      },
    );
  }
  openContextMenu({
    x,
    y,
    items,
    label: t("contextMenu.label"),
    anchor: anchor ?? messageEl ?? null,
  });
}

function selectionMenu(text: string, target: HTMLElement, x: number, y: number): void {
  const messageEl = target.closest<HTMLElement>(".message");
  const match = /^message:(\d+)$/.exec(messageEl?.dataset.messageKey ?? "");
  const rawMessage = match ? state.messages[Number(match[1])]?.text ?? text : text;
  openContextMenu({
    x,
    y,
    label: t("contextMenu.label"),
    anchor: messageEl,
    items: [
      {
        id: "copy",
        label: t("contextMenu.copy"),
        icon: "⎘",
        onSelect: () => void copyText(text).then((ok) => { if (ok) toast(t("chat.copied")); }),
      },
      {
        id: "copy-markdown",
        label: t("contextMenu.copyAsMarkdown"),
        icon: "M↓",
        onSelect: () => void copyText(rawMessage).then((ok) => { if (ok) toast(t("chat.copied")); }),
      },
    ],
  });
}

function openForElement(target: HTMLElement, x: number, y: number, anchor?: HTMLElement | null): boolean {
  if (isEditableTarget(target)) {
    editableMenu(target, x, y);
    return true;
  }
  const readOnlyField = target.closest<HTMLInputElement | HTMLTextAreaElement>("input, textarea");
  if (readOnlyField && readOnlyField.readOnly) {
    const start = readOnlyField.selectionStart ?? 0;
    const end = readOnlyField.selectionEnd ?? 0;
    if (end > start) {
      selectionMenu(readOnlyField.value.slice(start, end), target, x, y);
      return true;
    }
  }
  const selection = window.getSelection()?.toString() ?? "";
  if (selection.trim()) {
    selectionMenu(selection, target, x, y);
    return true;
  }
  const session = target.closest<HTMLElement>(
    "[data-session-node], [data-session-menu], [data-tree-session], [data-session-rename]",
  );
  if (session) {
    const id =
      session.dataset.sessionNode ??
      session.dataset.sessionMenu ??
      session.dataset.treeSession ??
      session.dataset.sessionRename ??
      "";
    if (id) {
      sessionMenu(id, x, y, anchor ?? session);
      return true;
    }
  }
  const project = target.closest<HTMLElement>("[data-project-node], [data-project-menu], [data-tree-project]");
  if (project) {
    const path = project.dataset.projectNode ?? project.dataset.projectMenu ?? project.dataset.treeProject ?? "";
    if (path) {
      projectMenu(path, x, y, anchor ?? project);
      return true;
    }
  }
  const message = target.closest<HTMLElement>(".message");
  if (message) {
    messageMenu(target, x, y, anchor ?? message);
    return true;
  }
  return false;
}

function openFromKeyboard(element: HTMLElement): boolean {
  const rect = element.getBoundingClientRect();
  const x = rect.left + 12;
  const y = rect.bottom + 2;
  return openForElement(element, x, y, element);
}

/** Wire delegated context menu handlers once during shell boot. */
export function bindContextMenus(nextBindings: ContextMenuBindings): void {
  if (typeof document === "undefined") return;
  bindings = nextBindings;
  document.addEventListener("contextmenu", (event) => {
    const target = event.target as HTMLElement | null;
    if (!target || typeof target.closest !== "function") return;
    // Suppress default browser menu even when no custom menu applies.
    event.preventDefault();
    openForElement(target, event.clientX, event.clientY);
  });

  document.addEventListener("keydown", (event) => {
    const keyboardMenu = event.key === "ContextMenu" || (event.shiftKey && event.key === "F10");
    if (keyboardMenu) {
      const active = document.activeElement as HTMLElement | null;
      if (!active || typeof active.closest !== "function") return;
      if (openFromKeyboard(active)) {
        event.preventDefault();
        event.stopPropagation();
      }
      return;
    }
    if (event.key === "F2" && !event.ctrlKey && !event.metaKey && !event.altKey) {
      const active = document.activeElement as HTMLElement | null;
      const session = active?.closest<HTMLElement>("[data-session-node], [data-tree-session]");
      const id = session?.dataset.sessionNode ?? session?.dataset.treeSession;
      if (id) {
        event.preventDefault();
        bindings.openRenameSessionDialog(id);
      }
    }
  });
}
