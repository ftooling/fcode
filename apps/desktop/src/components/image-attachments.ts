// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Clipboard/drag-drop image attachment helpers shared by the composer and
//! the Tauri drag-drop bridge. Mirrors Cline's validated clipboard pipeline:
//! supported MIME types only, deterministic names, size/dimension caps, and
//! explicit feedback on duplicates or rejected files.

import { isTauri } from "../api/client";
import { commands } from "../bindings";
import { state } from "../state/store";
import type { Attachment } from "../state/types";

export const MAX_IMAGES_PER_TURN = 4;
export const MAX_IMAGE_BYTES = 8 * 1024 * 1024;
export const MAX_IMAGE_DIMENSION = 8192;

export type AddImageFailure =
  | "too_many"
  | "too_large"
  | "dimensions"
  | "duplicate"
  | "unreadable";

export type AddImageResult =
  | { ok: true; attachment: Attachment }
  | { ok: false; reason: AddImageFailure };

const SUPPORTED_IMAGE_MIMES = new Set([
  "image/png",
  "image/jpeg",
  "image/webp",
  "image/gif",
]);

export function isSupportedImageMime(mime: string): boolean {
  return SUPPORTED_IMAGE_MIMES.has(String(mime ?? "").toLowerCase());
}

export function isImagePath(path: string): boolean {
  return /\.(?:png|jpe?g|webp|gif)$/i.test(String(path ?? "").trim());
}

function imageFingerprint(attachment: Attachment): string {
  const payload = attachment.dataBase64 ?? "";
  return [
    attachment.name ?? "",
    attachment.mimeType ?? "",
    attachment.sizeBytes ?? payload.length,
    attachment.width ?? 0,
    attachment.height ?? 0,
    payload.length,
    payload.slice(0, 48),
  ].join(":");
}

/** Validate and add one image attachment to the current composer state. */
export function addImageAttachment(attachment: Attachment): AddImageResult {
  if (!isSupportedImageMime(attachment.mimeType ?? "")) {
    return { ok: false, reason: "unreadable" };
  }
  if (!attachment.dataBase64) {
    return { ok: false, reason: "unreadable" };
  }
  const imageCount = state.attachments.filter((item) => item.kind === "image").length;
  if (imageCount >= MAX_IMAGES_PER_TURN) {
    return { ok: false, reason: "too_many" };
  }
  if (typeof attachment.sizeBytes === "number" && attachment.sizeBytes > MAX_IMAGE_BYTES) {
    return { ok: false, reason: "too_large" };
  }
  if (
    (attachment.width ?? 0) > MAX_IMAGE_DIMENSION ||
    (attachment.height ?? 0) > MAX_IMAGE_DIMENSION
  ) {
    return { ok: false, reason: "dimensions" };
  }
  const fingerprint = imageFingerprint(attachment);
  const duplicate = state.attachments.some(
    (item) => item.kind === "image" && imageFingerprint(item) === fingerprint,
  );
  if (duplicate) {
    return { ok: false, reason: "duplicate" };
  }
  state.attachments.push(attachment);
  return { ok: true, attachment };
}

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      resolve(typeof reader.result === "string" ? reader.result : "");
    };
    reader.onerror = () => reject(reader.error ?? new Error("failed to read image"));
    reader.readAsDataURL(file);
  });
}

function loadImageDimensions(dataUrl: string): Promise<{ width?: number; height?: number }> {
  return new Promise((resolve) => {
    if (typeof Image === "undefined") {
      resolve({});
      return;
    }
    const image = new Image();
    image.onload = () => {
      resolve({
        width: image.naturalWidth || image.width || undefined,
        height: image.naturalHeight || image.height || undefined,
      });
    };
    image.onerror = () => resolve({});
    image.src = dataUrl;
  });
}

function dataUrlToImage(file: File, dataUrl: string): Attachment | null {
  const match = /^data:([^;,]+)?(?:;base64)?,(.*)$/s.exec(dataUrl);
  if (!match) return null;
  const mimeType = (match[1] || file.type || "image/png").toLowerCase();
  if (!isSupportedImageMime(mimeType)) return null;
  const dataBase64 = match[2] ?? "";
  if (!dataBase64) return null;
  const extension = mimeType.split("/")[1]?.split("+")[0] || "png";
  const stamp = new Date().toISOString().replaceAll(":", "-").replace(/\.\d+Z$/, "");
  const name =
    file.name && file.name !== "image.png"
      ? file.name
      : `pasted-image-${stamp}.${extension === "jpeg" ? "jpg" : extension}`;
  return {
    name,
    path: "",
    kind: "image",
    mimeType,
    dataBase64,
    sizeBytes: file.size,
  };
}

export async function attachImageFile(file: File): Promise<AddImageResult> {
  try {
    if (file.type && !isSupportedImageMime(file.type)) {
      return { ok: false, reason: "unreadable" };
    }
    const dataUrl = await readFileAsDataUrl(file);
    const attachment = dataUrlToImage(file, dataUrl);
    if (!attachment) return { ok: false, reason: "unreadable" };
    if (file.size > MAX_IMAGE_BYTES) return { ok: false, reason: "too_large" };
    const dimensions = await loadImageDimensions(dataUrl);
    attachment.width = dimensions.width;
    attachment.height = dimensions.height;
    return addImageAttachment(attachment);
  } catch {
    return { ok: false, reason: "unreadable" };
  }
}

export async function readNativeClipboardImage(): Promise<AddImageResult> {
  try {
    const result = await commands.readClipboardImage();
    if (result.status !== "ok" || !result.data) {
      return { ok: false, reason: "unreadable" };
    }
    const image = result.data;
    return addImageAttachment({
      name: image.name,
      path: "",
      kind: "image",
      mimeType: image.mime_type,
      dataBase64: image.data_base64,
      width: image.width,
      height: image.height,
      sizeBytes: image.size_bytes,
    });
  } catch {
    return { ok: false, reason: "unreadable" };
  }
}

/** Read a dropped image path through the native Tauri command. */
export async function attachImagePath(path: string): Promise<AddImageResult> {
  if (!isTauri()) return { ok: false, reason: "unreadable" };
  try {
    const result = await commands.readImagePath(path);
    if (result.status !== "ok" || !result.data) {
      return { ok: false, reason: "unreadable" };
    }
    const image = result.data;
    return addImageAttachment({
      name: image.name,
      path: "",
      kind: "image",
      mimeType: image.mime_type,
      dataBase64: image.data_base64,
      width: image.width,
      height: image.height,
      sizeBytes: image.size_bytes,
    });
  } catch {
    return { ok: false, reason: "unreadable" };
  }
}
