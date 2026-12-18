// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Accessible single-image lightbox shared by composer attachments, chat
//! thumbnails, and markdown images. Mirrors Cline's image lightbox pattern:
//! a modal dialog with backdrop close, explicit close button, Escape support,
//! and focus restoration.

import { t } from "../i18n";
import { escapeHtml } from "../lib/format";

let activeClose: (() => void) | null = null;
let clicksBound = false;

function ensureOverlay(): HTMLElement {
  let overlay = document.querySelector<HTMLElement>("#image-lightbox");
  if (!overlay) {
    overlay = document.createElement("div");
    overlay.id = "image-lightbox";
    overlay.className = "image-lightbox";
    overlay.hidden = true;
    overlay.setAttribute("role", "dialog");
    overlay.setAttribute("aria-modal", "true");
    document.body.appendChild(overlay);
  }
  return overlay;
}

/** Open the shared lightbox for one image source (data/blob/http). */
export function openImageLightbox(src: string, alt = ""): void {
  if (!src) return;
  activeClose?.();
  const overlay = ensureOverlay();
  const previousFocus = document.activeElement as HTMLElement | null;
  const label = alt.trim() || t("chat.previewImageDefault");
  overlay.hidden = false;
  overlay.innerHTML = `<button type="button" class="image-lightbox-backdrop" data-image-lightbox-close="1" aria-label="${escapeHtml(t("common.close"))}" tabindex="-1"></button>
    <figure class="image-lightbox-figure">
      <img class="image-lightbox-image" src="${escapeHtml(src)}" alt="${escapeHtml(label)}">
      <figcaption class="image-lightbox-caption">${escapeHtml(label)}</figcaption>
      <button type="button" class="image-lightbox-close" data-image-lightbox-close="1" title="${escapeHtml(t("common.close"))}" aria-label="${escapeHtml(t("common.close"))}">×</button>
    </figure>`;
  const close = () => {
    overlay.hidden = true;
    overlay.innerHTML = "";
    document.removeEventListener("keydown", onKey, true);
    activeClose = null;
    previousFocus?.focus?.();
  };
  const onKey = (event: KeyboardEvent): void => {
    if (event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    close();
  };
  activeClose = close;
  overlay.onclick = (event) => {
    if ((event.target as HTMLElement | null)?.closest("[data-image-lightbox-close]")) {
      event.preventDefault();
      close();
    }
  };
  document.addEventListener("keydown", onKey, true);
  overlay.querySelector<HTMLElement>(".image-lightbox-close")?.focus();
}

export function closeImageLightbox(): void {
  activeClose?.();
}

/** Delegate clicks on previewable images across composer and chat surfaces. */
export function bindImagePreviewClicks(): void {
  if (clicksBound || typeof document === "undefined") return;
  clicksBound = true;
  document.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    if (!target || typeof target.closest !== "function") return;
    const image = target.closest<HTMLImageElement>(
      "img[data-image-preview], .message-image-thumb, .message-inline-image, .attachment-thumb",
    );
    if (!image) return;
    const src = image.currentSrc || image.src || image.getAttribute("src") || "";
    if (!src) return;
    event.preventDefault();
    openImageLightbox(src, image.alt || image.title || "");
  });
}
