// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Bounded validators for declarative vertical extension payloads.
//!
//! Pack manifests and daemon responses are untrusted input for the renderer.
//! Every status pill, setting, and guided action field is validated and
//! size-capped before it reaches the DOM; malformed or oversized payloads fail
//! closed with a typed error instead of rendering partial data.

export const MAX_STATUS_PILL_PAYLOAD_BYTES = 16 * 1024;
export const MAX_STATUS_PILLS = 12;
export const MAX_STATUS_PILL_LABEL_BYTES = 48;
export const MAX_STATUS_PILL_TEXT_BYTES = 64;
export const MAX_PACK_SETTINGS_PAYLOAD_BYTES = 64 * 1024;
export const MAX_PACK_SETTINGS = 32;
export const MAX_GUIDED_ACTION_FIELDS = 16;
export const MAX_FIELD_OPTIONS = 32;
export const MAX_PANEL_STRING_BYTES = 8192;

export const VERTICAL_TONES = ["neutral", "accent", "ok", "warn", "danger"] as const;
export const VERTICAL_FIELD_KINDS = ["bool", "string", "enum", "number"] as const;

export type VerticalTone = (typeof VERTICAL_TONES)[number];
export type VerticalFieldKind = (typeof VERTICAL_FIELD_KINDS)[number];
export type VerticalScalar = string | number | boolean | null;

export interface VerticalStatusPill {
  id: string;
  label: string;
  text: string;
  tone: VerticalTone;
  ok: boolean;
  error: string;
}

export interface VerticalPackSetting {
  key: string;
  label: string;
  kind: VerticalFieldKind;
  description: string;
  value: VerticalScalar;
  persisted: boolean;
  options: string[];
  min?: number;
  max?: number;
  minLength?: number;
  maxLength?: number;
}

export interface VerticalActionField {
  key: string;
  label: string;
  kind: VerticalFieldKind;
  description: string;
  required: boolean;
  defaultValue?: VerticalScalar;
  options: string[];
  min?: number;
  max?: number;
  minLength?: number;
  maxLength?: number;
}

function utf8Bytes(text: string): number {
  if (typeof TextEncoder !== "undefined") {
    return new TextEncoder().encode(text).length;
  }
  return unescape(encodeURIComponent(text)).length;
}

function payloadBytes(value: unknown): number {
  try {
    const text = JSON.stringify(value);
    return text === undefined ? Number.POSITIVE_INFINITY : utf8Bytes(text);
  } catch {
    return Number.POSITIVE_INFINITY;
  }
}

function hasControlChar(text: string): boolean {
  for (let index = 0; index < text.length; index += 1) {
    const code = text.charCodeAt(index);
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) return true;
  }
  return false;
}

function boundedText(
  value: unknown,
  field: string,
  maxBytes: number,
  allowEmpty = false,
): string {
  if (typeof value !== "string") {
    throw new Error(`${field} must be a string`);
  }
  if ((!allowEmpty && value.trim().length === 0) || utf8Bytes(value) > maxBytes || hasControlChar(value)) {
    throw new Error(`${field} is invalid or exceeds ${maxBytes} bytes`);
  }
  return value;
}

function validKey(value: string): boolean {
  return /^[A-Za-z0-9_.-]{1,64}$/.test(value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function optionalFiniteNumber(value: unknown, field: string): number | undefined {
  if (value === undefined || value === null) return undefined;
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error(`${field} must be a finite number`);
  }
  return value;
}

function optionalNonNegativeInt(value: unknown, field: string): number | undefined {
  if (value === undefined || value === null) return undefined;
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0) {
    throw new Error(`${field} must be a non-negative integer`);
  }
  return value;
}

function allowedKind(value: unknown, field: string): VerticalFieldKind {
  if (typeof value !== "string" || !(VERTICAL_FIELD_KINDS as readonly string[]).includes(value)) {
    throw new Error(`${field} kind is invalid`);
  }
  return value as VerticalFieldKind;
}

function boundedScalar(
  value: unknown,
  field: string,
  constraints: { kind: VerticalFieldKind; minLength?: number; maxLength?: number },
): VerticalScalar | undefined {
  if (value === undefined || value === null) return undefined;
  if (typeof value === "string") {
    if (hasControlChar(value)) {
      throw new Error(`${field} is invalid or exceeds bounds`);
    }
    const bytes = utf8Bytes(value);
    if (bytes > MAX_PANEL_STRING_BYTES) {
      throw new Error(`${field} exceeds ${MAX_PANEL_STRING_BYTES} bytes`);
    }
    if (constraints.kind === "string") {
      const length = [...value].length;
      if (constraints.minLength !== undefined && length < constraints.minLength) {
        throw new Error(`${field} must be at least ${constraints.minLength} characters`);
      }
      if (
        constraints.maxLength !== undefined &&
        (length > constraints.maxLength || bytes > constraints.maxLength)
      ) {
        throw new Error(`${field} must be at most ${constraints.maxLength} characters`);
      }
    }
    return value;
  }
  if (typeof value === "boolean") return value;
  if (typeof value === "number" && Number.isFinite(value)) return value;
  throw new Error(`${field} must be a scalar value`);
}

function parseOptions(value: unknown, field: string): string[] {
  if (value === undefined || value === null) return [];
  if (!Array.isArray(value)) throw new Error(`${field} must be an array`);
  if (value.length > MAX_FIELD_OPTIONS) {
    throw new Error(`${field} exceeds ${MAX_FIELD_OPTIONS} entries`);
  }
  return value.map((option, index) =>
    boundedText(option, `${field}[${index}]`, 120, false),
  );
}

function verifyScalarMatchesKind(kind: VerticalFieldKind, value: VerticalScalar, field: string): void {
  if (value === null) return;
  if (kind === "bool" && typeof value !== "boolean") {
    throw new Error(`${field} must be a boolean`);
  }
  if ((kind === "string" || kind === "enum") && typeof value !== "string") {
    throw new Error(`${field} must be a string`);
  }
  if (kind === "number" && (typeof value !== "number" || !Number.isFinite(value))) {
    throw new Error(`${field} must be a finite number`);
  }
}

function parseTone(value: unknown, field: string): VerticalTone {
  if (value === undefined || value === null) return "neutral";
  if (typeof value !== "string" || !(VERTICAL_TONES as readonly string[]).includes(value)) {
    throw new Error(`${field} is invalid`);
  }
  return value as VerticalTone;
}

/** Validate a daemon status-pill response, failing closed on any malformed entry. */
export function parseStatusPillsPayload(value: unknown): VerticalStatusPill[] {
  if (payloadBytes(value) > MAX_STATUS_PILL_PAYLOAD_BYTES) {
    throw new Error(`status pill payload exceeds ${MAX_STATUS_PILL_PAYLOAD_BYTES} bytes`);
  }
  if (!isRecord(value)) {
    throw new Error("status pill payload must be a JSON object");
  }
  if (!Array.isArray(value.status_pills)) {
    throw new Error("status pill payload must contain a status_pills array");
  }
  const raw = value.status_pills;
  if (raw.length > MAX_STATUS_PILLS) {
    throw new Error(`status pill payload exceeds ${MAX_STATUS_PILLS} entries`);
  }
  return raw.map((entry, index) => {
    const field = `status_pills[${index}]`;
    if (!isRecord(entry)) throw new Error(`${field} must be an object`);
    const id = boundedText(entry.id, `${field}.id`, 48);
    if (!validKey(id)) throw new Error(`${field}.id is invalid`);
    const label = boundedText(entry.label, `${field}.label`, MAX_STATUS_PILL_LABEL_BYTES);
    const tone = parseTone(entry.tone, `${field}.tone`);
    if (typeof entry.ok !== "boolean") throw new Error(`${field}.ok must be a boolean`);
    let text = "";
    let error = "";
    if (entry.ok) {
      text = boundedText(entry.text, `${field}.text`, MAX_STATUS_PILL_TEXT_BYTES);
    } else if (entry.error !== undefined && entry.error !== null) {
      error = boundedText(entry.error, `${field}.error`, 160, true);
    }
    return { id, label, text, tone, ok: entry.ok, error };
  });
}

/** Validate a daemon pack settings response, failing closed on malformed data. */
export function parsePackSettingsPayload(value: unknown): VerticalPackSetting[] {
  if (payloadBytes(value) > MAX_PACK_SETTINGS_PAYLOAD_BYTES) {
    throw new Error(`pack settings payload exceeds ${MAX_PACK_SETTINGS_PAYLOAD_BYTES} bytes`);
  }
  if (!isRecord(value)) {
    throw new Error("pack settings payload must be a JSON object");
  }
  if (!Array.isArray(value.settings)) {
    throw new Error("pack settings payload must contain a settings array");
  }
  const raw = value.settings;
  if (raw.length > MAX_PACK_SETTINGS) {
    throw new Error(`pack settings exceed ${MAX_PACK_SETTINGS} entries`);
  }
  return raw.map((entry, index) => {
    const field = `settings[${index}]`;
    if (!isRecord(entry)) throw new Error(`${field} must be an object`);
    const key = boundedText(entry.key, `${field}.key`, 64);
    if (!validKey(key)) throw new Error(`${field}.key is invalid`);
    const label = boundedText(entry.label, `${field}.label`, 120);
    const kind = allowedKind(entry.kind, `${field}`);
    const description = entry.description === undefined || entry.description === null
      ? ""
      : boundedText(entry.description, `${field}.description`, 240, true);
    const options = parseOptions(entry.options, `${field}.options`);
    const min = optionalFiniteNumber(entry.min, `${field}.min`);
    const max = optionalFiniteNumber(entry.max, `${field}.max`);
    const minLength = optionalNonNegativeInt(entry.min_length ?? entry.minLength, `${field}.min_length`);
    const maxLength = optionalNonNegativeInt(entry.max_length ?? entry.maxLength, `${field}.max_length`);
    const rawValue = entry.value === undefined || entry.value === null
      ? null
      : boundedScalar(entry.value, `${field}.value`, { kind, minLength, maxLength });
    const scalar = rawValue === undefined ? null : rawValue;
    verifyScalarMatchesKind(kind, scalar, `${field}.value`);
    if (kind === "enum" && scalar !== null && typeof scalar === "string") {
      if (options.length > 0 && !options.includes(scalar)) {
        throw new Error(`${field}.value is not a declared option`);
      }
    }
    if (kind === "number" && typeof scalar === "number") {
      if (min !== undefined && scalar < min) {
        throw new Error(`${field}.value must be at least ${min}`);
      }
      if (max !== undefined && scalar > max) {
        throw new Error(`${field}.value must be at most ${max}`);
      }
    }
    const persisted = entry.persisted === true;
    const setting: VerticalPackSetting = {
      key,
      label,
      kind,
      description,
      value: scalar,
      persisted,
      options,
    };
    if (min !== undefined) setting.min = min;
    if (max !== undefined) setting.max = max;
    if (minLength !== undefined) setting.minLength = minLength;
    if (maxLength !== undefined) setting.maxLength = maxLength;
    return setting;
  });
}

/** Validate guided action fields declared on a panel action. */
export function parseGuidedActionFields(value: unknown): VerticalActionField[] {
  if (value === undefined || value === null) return [];
  if (!Array.isArray(value)) {
    throw new Error("action fields must be an array");
  }
  if (value.length > MAX_GUIDED_ACTION_FIELDS) {
    throw new Error(`action fields exceed ${MAX_GUIDED_ACTION_FIELDS} entries`);
  }
  return value.map((entry, index) => {
    const field = `fields[${index}]`;
    if (!isRecord(entry)) throw new Error(`${field} must be an object`);
    const key = boundedText(entry.key, `${field}.key`, 64);
    if (!validKey(key)) throw new Error(`${field}.key is invalid`);
    const label = boundedText(entry.label, `${field}.label`, 120);
    const kind = allowedKind(entry.kind, `${field}`);
    const description = entry.description === undefined || entry.description === null
      ? ""
      : boundedText(entry.description, `${field}.description`, 240, true);
    const required = entry.required === true;
    const options = parseOptions(entry.options, `${field}.options`);
    if (kind === "enum" && options.length === 0) {
      throw new Error(`${field}.options must not be empty for enum fields`);
    }
    const min = optionalFiniteNumber(entry.min, `${field}.min`);
    const max = optionalFiniteNumber(entry.max, `${field}.max`);
    const minLength = optionalNonNegativeInt(entry.min_length ?? entry.minLength, `${field}.min_length`);
    const maxLength = optionalNonNegativeInt(entry.max_length ?? entry.maxLength, `${field}.max_length`);
    const defaultValue = boundedScalar(entry.default ?? entry.defaultValue, `${field}.default`, {
      kind,
      minLength,
      maxLength,
    });
    if (defaultValue !== undefined) {
      verifyScalarMatchesKind(kind, defaultValue, `${field}.default`);
      if (kind === "enum" && typeof defaultValue === "string" && !options.includes(defaultValue)) {
        throw new Error(`${field}.default is not a declared option`);
      }
      if (kind === "number" && typeof defaultValue === "number") {
        if (min !== undefined && defaultValue < min) {
          throw new Error(`${field}.default must be at least ${min}`);
        }
        if (max !== undefined && defaultValue > max) {
          throw new Error(`${field}.default must be at most ${max}`);
        }
      }
    }
    const parsed: VerticalActionField = {
      key,
      label,
      kind,
      description,
      required,
      options,
    };
    if (defaultValue !== undefined) parsed.defaultValue = defaultValue;
    if (min !== undefined) parsed.min = min;
    if (max !== undefined) parsed.max = max;
    if (minLength !== undefined) parsed.minLength = minLength;
    if (maxLength !== undefined) parsed.maxLength = maxLength;
    return parsed;
  });
}

export type VerticalFormRawValue = string | boolean | undefined;

export interface VerticalFormResult<T> {
  ok: boolean;
  values?: T;
  error?: string;
}

function setOwnValue<T>(target: Record<string, T>, key: string, value: T): void {
  Object.defineProperty(target, key, {
    value,
    enumerable: true,
    configurable: true,
    writable: true,
  });
}

function ownValue<T>(source: Record<string, T>, key: string): T | undefined {
  return Object.prototype.hasOwnProperty.call(source, key) ? source[key] : undefined;
}

function coerceFieldInput(
  definition: {
    key: string;
    kind: VerticalFieldKind;
    required?: boolean;
    options: string[];
    min?: number;
    max?: number;
    minLength?: number;
    maxLength?: number;
  },
  raw: VerticalFormRawValue,
  preserveEmptyString = false,
): { present: boolean; value?: VerticalScalar } | { error: string } {
  const { key, kind } = definition;
  if (kind === "bool") {
    if (raw === undefined) {
      return definition.required ? { error: `missing required field \`${key}\`` } : { present: false };
    }
    return { present: true, value: raw === true || raw === "true" };
  }
  const text = raw === undefined ? "" : String(raw);
  if (kind === "number") {
    const trimmed = text.trim();
    if (!trimmed) {
      return definition.required
        ? { error: `missing required field \`${key}\`` }
        : { present: false };
    }
    const number = Number(trimmed);
    if (!Number.isFinite(number)) return { error: `invalid field \`${key}\`: must be a finite number` };
    if (definition.min !== undefined && number < definition.min) {
      return { error: `invalid field \`${key}\`: must be at least ${definition.min}` };
    }
    if (definition.max !== undefined && number > definition.max) {
      return { error: `invalid field \`${key}\`: must be at most ${definition.max}` };
    }
    return { present: true, value: number };
  }
  if (!text) {
    if (preserveEmptyString && kind === "string" && raw !== undefined) {
      if (definition.required) {
        return { error: `missing required field \`${key}\`` };
      }
      if (definition.minLength !== undefined && definition.minLength > 0) {
        return { error: `invalid field \`${key}\`: must be at least ${definition.minLength} characters` };
      }
      return { present: true, value: "" };
    }
    return definition.required
      ? { error: `missing required field \`${key}\`` }
      : { present: false };
  }
  if (hasControlChar(text)) {
    return { error: `invalid field \`${key}\`: control characters are not allowed` };
  }
  if (kind === "enum") {
    if (!definition.options.includes(text)) {
      return { error: `invalid field \`${key}\`: must match a declared option` };
    }
    return { present: true, value: text };
  }
  const length = [...text].length;
  if (definition.minLength !== undefined && length < definition.minLength) {
    return { error: `invalid field \`${key}\`: must be at least ${definition.minLength} characters` };
  }
  if (
    (definition.maxLength !== undefined && length > definition.maxLength) ||
    utf8Bytes(text) > 8192 ||
    (definition.maxLength !== undefined && utf8Bytes(text) > definition.maxLength)
  ) {
    const limit = definition.maxLength ?? 8192;
    return { error: `invalid field \`${key}\`: must be at most ${limit} characters` };
  }
  return { present: true, value: text };
}

/** Validate and type guided action form values before calling the daemon. */
export function buildGuidedFieldsPayload(
  fields: VerticalActionField[],
  rawValues: Record<string, VerticalFormRawValue>,
): VerticalFormResult<Record<string, VerticalScalar>> {
  const values: Record<string, VerticalScalar> = {};
  for (const field of fields) {
    const coerced = coerceFieldInput(field, ownValue(rawValues, field.key), true);
    if ("error" in coerced) return { ok: false, error: coerced.error };
    if (!coerced.present) continue;
    if (coerced.value !== undefined) setOwnValue(values, field.key, coerced.value);
  }
  return { ok: true, values };
}

/** Validate and type pack settings form values before the PUT request. */
export function buildSettingsValuesPayload(
  settings: VerticalPackSetting[],
  rawValues: Record<string, VerticalFormRawValue>,
): VerticalFormResult<Record<string, VerticalScalar>> {
  const values: Record<string, VerticalScalar> = {};
  for (const setting of settings) {
    const coerced = coerceFieldInput(
      { ...setting, required: false },
      ownValue(rawValues, setting.key),
    );
    if ("error" in coerced) return { ok: false, error: coerced.error };
    if (!coerced.present) continue;
    if (coerced.value !== undefined) setOwnValue(values, setting.key, coerced.value);
  }
  return { ok: true, values };
}

/** True when a status pill tone token is safe for a CSS class suffix. */
export function safeVerticalTone(value: unknown): VerticalTone {
  return typeof value === "string" && (VERTICAL_TONES as readonly string[]).includes(value)
    ? (value as VerticalTone)
    : "neutral";
}
