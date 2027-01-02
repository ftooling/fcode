// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Safe, escaped declarative vertical panel renderer (schema_version 1).
//! No plugin HTML, CSS, or JavaScript is ever interpreted.

import { t } from "../i18n";
import { escapeHtml, type Json } from "../lib/format";
import {
  MAX_PACK_SETTINGS_PAYLOAD_BYTES,
  MAX_STATUS_PILL_PAYLOAD_BYTES,
  parseGuidedActionFields,
  parsePackSettingsPayload,
  parseStatusPillsPayload,
  safeVerticalTone,
  type VerticalActionField,
  type VerticalPackSetting,
  type VerticalStatusPill,
} from "../lib/vertical-contracts";
import { state } from "../state/store";

export {
  buildGuidedFieldsPayload,
  buildSettingsValuesPayload,
  parseGuidedActionFields,
  parsePackSettingsPayload,
  parseStatusPillsPayload,
} from "../lib/vertical-contracts";
export type {
  VerticalActionField,
  VerticalPackSetting,
  VerticalStatusPill,
} from "../lib/vertical-contracts";

export type PanelAction = {
  id?: string;
  label?: string;
  command?: string;
  args?: string[];
  fields?: unknown;
};

type PanelLike = {
  id?: string;
  title?: string;
  kind?: string;
  slot?: string;
  actions?: PanelAction[];
};

export function activeVerticalPack(): any | null {
  return (state as any).activeVertical ?? null;
}

export function activeVerticalPanels(slot: string): PanelLike[] {
  const pack = activeVerticalPack();
  const panels = Array.isArray(pack?.panels) ? (pack.panels as PanelLike[]) : [];
  return panels.filter((panel) => panel.slot === slot);
}

function toneClass(tone: unknown): string {
  return safeVerticalTone(tone);
}

function verticalIdentity(): { plugin: string; vertical: string } {
  const pack = activeVerticalPack();
  const plugin = String(pack?.plugin ?? pack?.id ?? "");
  const vertical = String(pack?.id ?? plugin);
  return { plugin, vertical };
}

function fieldControl(
  field: VerticalActionField,
  index: number,
  prefix: string,
  datasetName: "vertical-field" | "vertical-setting",
): string {
  const id = `${prefix}-${index}`;
  const key = escapeHtml(field.key);
  const label = escapeHtml(field.label);
  const description = field.description
    ? `<small class="hint">${escapeHtml(field.description)}</small>`
    : "";
  const requiredMark = field.kind !== "bool" && ("required" in field && field.required)
    ? ` <span class="vertical-required" aria-hidden="true">*</span>`
    : "";
  const labelHtml = `<label for="${id}">${label}${requiredMark}</label>`;
  const bounds = [
    field.required ? ` data-required="true"` : "",
    field.min !== undefined ? ` data-min="${escapeHtml(String(field.min))}"` : "",
    field.max !== undefined ? ` data-max="${escapeHtml(String(field.max))}"` : "",
    field.minLength !== undefined ? ` data-min-length="${escapeHtml(String(field.minLength))}"` : "",
    field.maxLength !== undefined ? ` data-max-length="${escapeHtml(String(field.maxLength))}"` : "",
  ].join("");
  const common = `id="${id}" name="${key}" data-${datasetName}="${key}" data-kind="${field.kind}"${bounds}`;
  let control = "";
  if (field.kind === "bool") {
    const checked = field.defaultValue === true ? " checked" : "";
    control = `<input type="checkbox" ${common}${checked}>`;
  } else if (field.kind === "enum") {
    const current = field.defaultValue === undefined || field.defaultValue === null
      ? ""
      : String(field.defaultValue);
    const options = field.options
      .map((option) => {
        const selected = current === option ? " selected" : "";
        return `<option value="${escapeHtml(option)}"${selected}>${escapeHtml(option)}</option>`;
      })
      .join("");
    const placeholder = current === "" || !field.required
      ? `<option value="">${escapeHtml(t("vertical.chooseOption"))}</option>`
      : "";
    control = `<select ${common}>${placeholder}${options}</select>`;
  } else if (field.kind === "number") {
    const value = typeof field.defaultValue === "number" && Number.isFinite(field.defaultValue)
      ? String(field.defaultValue)
      : "";
    const min = field.min !== undefined ? ` min="${escapeHtml(String(field.min))}"` : "";
    const max = field.max !== undefined ? ` max="${escapeHtml(String(field.max))}"` : "";
    control = `<input type="number" step="any" ${common} value="${escapeHtml(value)}"${min}${max}>`;
  } else {
    const value = typeof field.defaultValue === "string" ? field.defaultValue : "";
    const maxLength = field.maxLength !== undefined
      ? ` maxlength="${escapeHtml(String(field.maxLength))}"`
      : "";
    const minLength = field.minLength !== undefined
      ? ` minlength="${escapeHtml(String(field.minLength))}"`
      : "";
    control = `<input type="text" ${common} value="${escapeHtml(value)}"${minLength}${maxLength} autocomplete="off" spellcheck="false">`;
  }
  return `<div class="vertical-field-row">${labelHtml}${control}${description}</div>`;
}

function guidedActionForm(
  panel: PanelLike,
  action: { id: string; label: string; command: string },
  fields: VerticalActionField[],
): string {
  const { plugin, vertical } = verticalIdentity();
  const panelId = String(panel.id ?? "");
  const prefix = `vertical-field-${escapeHtml(panelId)}-${escapeHtml(action.id)}`;
  const controls = fields
    .map((field, index) => fieldControl(field, index, prefix, "vertical-field"))
    .join("");
  const formId = `vertical-action-form-${escapeHtml(panelId)}-${escapeHtml(action.id)}`;
  return `<form id="${formId}" class="vertical-action-form side-form" data-vertical-action-form="1" data-vertical-action="${escapeHtml(action.id)}" data-vertical-command="${escapeHtml(action.command)}" data-vertical-panel="${escapeHtml(panelId)}" data-vertical-plugin="${escapeHtml(plugin)}" data-vertical-id="${escapeHtml(vertical)}">
    <div class="vertical-action-form-head"><strong>${escapeHtml(action.label)}</strong></div>
    ${controls}
    <button type="submit" class="ghost-button small vertical-action-submit">${escapeHtml(action.label)}</button>
  </form>`;
}

function panelActionsHtml(panel: PanelLike, payloadActions?: Json[]): string {
  const fromPayload = Array.isArray(payloadActions) ? payloadActions : [];
  const declared = Array.isArray(panel.actions) ? panel.actions : [];
  const actions = fromPayload.length > 0 ? fromPayload : declared;
  if (actions.length === 0) return "";
  const rendered = actions
    .map((raw: any) => {
      const id = String(raw?.id ?? "");
      const label = String(raw?.label ?? id);
      const command = String(raw?.command ?? "");
      const args = Array.isArray(raw?.args) ? raw.args.map(String) : [];
      if (!command) return "";
      const declaredAction = declared.find((entry) => String(entry?.id ?? "") === id);
      const rawFields = raw?.fields ?? declaredAction?.fields;
      if (rawFields !== undefined && rawFields !== null) {
        let fields: VerticalActionField[];
        try {
          fields = parseGuidedActionFields(rawFields);
        } catch (error) {
          return `<div class="vertical-panel-error" role="alert">${escapeHtml(t("vertical.invalidActionFields", { error: String((error as Error)?.message ?? error) }))}</div>`;
        }
        if (fields.length > 0) {
          return guidedActionForm(panel, { id, label, command }, fields);
        }
      }
      return `<button type="button" class="ghost-button small vertical-action" data-vertical-action="${escapeHtml(id)}" data-vertical-command="${escapeHtml(command)}" data-vertical-args="${escapeHtml(JSON.stringify(args))}">${escapeHtml(label)}</button>`;
    })
    .filter(Boolean)
    .join("");
  return rendered ? `<div class="vertical-panel-actions">${rendered}</div>` : "";
}

/** Render one validated panel object safely. */
export function renderPanelPayload(panel: PanelLike, data: Json | undefined, error?: string): string {
  const id = String(panel.id ?? "");
  const title = String(panel.title ?? id);
  const kind = String(panel.kind ?? "");
  const cached = (state as any).verticalPanelData?.[id] as { loading?: boolean } | undefined;
  const header = `<div class="vertical-panel-head"><strong>${escapeHtml(title)}</strong><span class="vertical-panel-kind">${escapeHtml(kind)}</span><button type="button" class="ghost-button small" data-vertical-refresh="${escapeHtml(id)}" aria-label="${escapeHtml(t("vertical.refresh", { title }))}">${escapeHtml(t("common.refresh") || "Refresh")}</button></div>`;
  if (error) {
    return `<section class="vertical-panel" data-vertical-panel="${escapeHtml(id)}" data-panel-kind="${escapeHtml(kind)}" aria-label="${escapeHtml(title)}">${header}<div class="vertical-panel-error" role="alert">${escapeHtml(error)}</div></section>`;
  }
  if (cached?.loading && (!data || typeof data !== "object")) {
    return `<section class="vertical-panel" data-vertical-panel="${escapeHtml(id)}" data-panel-kind="${escapeHtml(kind)}" aria-label="${escapeHtml(title)}" aria-busy="true">${header}<div class="vertical-panel-empty">${escapeHtml(t("vertical.loading"))}</div></section>`;
  }
  if (!data || typeof data !== "object") {
    return `<section class="vertical-panel" data-vertical-panel="${escapeHtml(id)}" data-panel-kind="${escapeHtml(kind)}" aria-label="${escapeHtml(title)}">${header}<div class="vertical-panel-empty">${escapeHtml(t("vertical.noData"))}</div>${panelActionsHtml(panel)}</section>`;
  }
  const object = data as Record<string, any>;
  let body = "";
  if (kind === "status_ledger") {
    const badge = object.badge && typeof object.badge === "object"
      ? `<span class="vertical-badge-tone ${toneClass(object.badge.tone)}">${escapeHtml(String(object.badge.label ?? ""))}</span>`
      : "";
    const items = (Array.isArray(object.items) ? object.items : [])
      .map((item: any) => `<div class="vertical-ledger-row tone-${toneClass(item?.tone)}"><span>${escapeHtml(String(item?.label ?? ""))}</span><strong>${escapeHtml(String(item?.value ?? ""))}</strong></div>`)
      .join("");
    body = `${badge}<div class="vertical-ledger">${items || `<div class="vertical-panel-empty">${escapeHtml(t("vertical.noItems"))}</div>`}</div>`;
  } else if (kind === "key_value") {
    const entries = (Array.isArray(object.entries) ? object.entries : [])
      .map((entry: any) => `<div class="vertical-kv-row"><span>${escapeHtml(String(entry?.key ?? ""))}</span><strong>${escapeHtml(String(entry?.value ?? ""))}</strong></div>`)
      .join("");
    body = `<div class="vertical-kv">${entries || `<div class="vertical-panel-empty">${escapeHtml(t("vertical.noEntries"))}</div>`}</div>`;
  } else if (kind === "table") {
    const columns = (Array.isArray(object.columns) ? object.columns : []).map((column: any) => `<th>${escapeHtml(String(column))}</th>`).join("");
    const rows = (Array.isArray(object.rows) ? object.rows : [])
      .map((row: any) => {
        const cells = (Array.isArray(row) ? row : []).map((cell: any) => `<td>${escapeHtml(String(cell))}</td>`).join("");
        return `<tr>${cells}</tr>`;
      })
      .join("");
    body = rows
      ? `<div class="vertical-table-wrap"><table class="vertical-table"><thead><tr>${columns}</tr></thead><tbody>${rows}</tbody></table></div>`
      : `<div class="vertical-panel-empty">${escapeHtml(t("vertical.noRows"))}</div>`;
  } else if (kind === "log_stream") {
    const lines = (Array.isArray(object.lines) ? object.lines : [])
      .map((line: any) => {
        const level = String(line?.level ?? "info");
        const safeLevel = ["info", "warn", "error"].includes(level) ? level : "info";
        return `<div class="vertical-log-line level-${safeLevel}"><span class="vertical-log-ts">${escapeHtml(String(line?.ts ?? ""))}</span><span class="vertical-log-level">${escapeHtml(safeLevel)}</span><span>${escapeHtml(String(line?.text ?? ""))}</span></div>`;
      })
      .join("");
    body = `<div class="vertical-log">${lines || `<div class="vertical-panel-empty">${escapeHtml(t("vertical.noLogLines"))}</div>`}</div>`;
  } else if (kind === "action_bar") {
    body = panelActionsHtml(panel, Array.isArray(object.actions) ? object.actions : undefined);
  } else {
    body = `<div class="vertical-panel-error">${escapeHtml(t("vertical.unsupportedKind"))}</div>`;
  }
  const actions = kind === "action_bar" ? "" : panelActionsHtml(panel);
  return `<section class="vertical-panel" data-vertical-panel="${escapeHtml(id)}" data-panel-kind="${escapeHtml(kind)}" aria-label="${escapeHtml(title)}">${header}${body}${actions}</section>`;
}

export function renderPanelSlot(slot: string): string {
  const panels = activeVerticalPanels(slot);
  if (panels.length === 0) return "";
  return panels
    .map((panel) => {
      const id = String(panel.id ?? "");
      const cached = (state as any).verticalPanelData?.[id] as { data?: Json; error?: string; loading?: boolean } | undefined;
      return renderPanelPayload(panel, cached?.data, cached?.error);
    })
    .join("");
}

/** Render escaped status pills with whitelisted tone tokens only. */
export function renderStatusPillsMarkup(pills: unknown, error = ""): string {
  if (error) {
    return `<span class="vertical-status-pills-error" role="alert">${escapeHtml(error)}</span>`;
  }
  let parsed: VerticalStatusPill[];
  try {
    const payload = Array.isArray(pills) ? { status_pills: pills } : pills;
    parsed = parseStatusPillsPayload(payload);
  } catch (parseError) {
    const message = String((parseError as Error)?.message ?? parseError);
    return `<span class="vertical-status-pills-error" role="alert">${escapeHtml(t("vertical.statusPillsInvalid", { error: message }))}</span>`;
  }
  if (parsed.length === 0) return "";
  return parsed
    .map((pill) => {
      const tone = safeVerticalTone(pill.tone);
      const text = pill.ok ? pill.text : (pill.error || t("vertical.pillFailed"));
      const title = pill.error || pill.label;
      return `<span class="vertical-status-pill tone-${tone}${pill.ok ? "" : " vertical-status-pill-failed"}" data-vertical-status-pill="${escapeHtml(pill.id)}" title="${escapeHtml(title)}"><span class="vertical-status-pill-label">${escapeHtml(pill.label)}</span><strong>${escapeHtml(text)}</strong></span>`;
    })
    .join("");
}

function settingControl(setting: VerticalPackSetting, index: number): string {
  const id = `vertical-setting-${index}`;
  const key = escapeHtml(setting.key);
  const label = escapeHtml(setting.label);
  const description = setting.description
    ? `<small class="hint">${escapeHtml(setting.description)}</small>`
    : "";
  const persisted = `<span class="meta">${escapeHtml(setting.persisted ? t("vertical.settingSaved") : t("vertical.settingDefault"))}</span>`;
  const labelHtml = `<label for="${id}">${label} ${persisted}</label>`;
  const common = `id="${id}" name="${key}" data-vertical-setting="${key}" data-kind="${setting.kind}"`;
  let control = "";
  if (setting.kind === "bool") {
    const checked = setting.value === true ? " checked" : "";
    control = `<input type="checkbox" ${common}${checked}>`;
  } else if (setting.kind === "enum") {
    const current = setting.value === null || setting.value === undefined ? "" : String(setting.value);
    const options = setting.options
      .map((option) => {
        const selected = current === option ? " selected" : "";
        return `<option value="${escapeHtml(option)}"${selected}>${escapeHtml(option)}</option>`;
      })
      .join("");
    const placeholder = current === "" ? `<option value="">${escapeHtml(t("vertical.chooseOption"))}</option>` : "";
    control = `<select ${common}>${placeholder}${options}</select>`;
  } else if (setting.kind === "number") {
    const value = typeof setting.value === "number" && Number.isFinite(setting.value)
      ? String(setting.value)
      : "";
    const min = setting.min !== undefined ? ` min="${escapeHtml(String(setting.min))}"` : "";
    const max = setting.max !== undefined ? ` max="${escapeHtml(String(setting.max))}"` : "";
    control = `<input type="number" step="any" ${common} value="${escapeHtml(value)}"${min}${max}>`;
  } else {
    const value = typeof setting.value === "string" ? setting.value : "";
    const maxLength = setting.maxLength !== undefined
      ? ` maxlength="${escapeHtml(String(setting.maxLength))}"`
      : "";
    const minLength = setting.minLength !== undefined
      ? ` minlength="${escapeHtml(String(setting.minLength))}"`
      : "";
    control = `<input type="text" ${common} value="${escapeHtml(value)}"${minLength}${maxLength} autocomplete="off" spellcheck="false">`;
  }
  return `<div class="vertical-field-row">${labelHtml}${control}${description}</div>`;
}

/** Render declarative pack settings controls, failing closed on malformed data. */
export function renderSettingsFormMarkup(pack: any, settings: unknown, error = ""): string {
  const target = String(pack?.id ?? pack?.plugin ?? "");
  if (!target) return "";
  if (error) {
    return `<div class="vertical-settings-form" data-vertical-settings-section="1"><div class="vertical-panel-head"><strong>${escapeHtml(t("vertical.settingsTitle"))}</strong></div><div class="vertical-panel-error" role="alert">${escapeHtml(t("vertical.settingsInvalid", { error }))}</div></div>`;
  }
  if (!Array.isArray(settings) || settings.length === 0) return "";
  let parsed: VerticalPackSetting[];
  try {
    parsed = parsePackSettingsPayload({ settings });
  } catch (parseError) {
    const message = String((parseError as Error)?.message ?? parseError);
    return `<div class="vertical-settings-form" data-vertical-settings-section="1"><div class="vertical-panel-head"><strong>${escapeHtml(t("vertical.settingsTitle"))}</strong></div><div class="vertical-panel-error" role="alert">${escapeHtml(t("vertical.settingsInvalid", { error: message }))}</div></div>`;
  }
  if (parsed.length === 0) return "";
  const controls = parsed.map((setting, index) => settingControl(setting, index)).join("");
  return `<form class="vertical-settings-form side-form" id="vertical-settings-form" data-vertical-settings-form="1" data-vertical-target="${escapeHtml(target)}">
    <div class="vertical-panel-head"><strong>${escapeHtml(t("vertical.settingsTitle"))}</strong><span class="meta">${escapeHtml(t("vertical.settingsHint"))}</span></div>
    ${controls}
    <button type="submit" class="primary-button small">${escapeHtml(t("vertical.settingsSave"))}</button>
  </form>`;
}


/** Collect raw values from a declarative settings or guided-action form. */
export function collectVerticalFormValues(
  form: { querySelectorAll(selector: string): ArrayLike<Element> },
  attribute: "data-vertical-setting" | "data-vertical-field",
): Record<string, string | boolean> {
  const values: Record<string, string | boolean> = {};
  const write = (key: string, value: string | boolean) => {
    Object.defineProperty(values, key, {
      value,
      enumerable: true,
      configurable: true,
      writable: true,
    });
  };
  const controls = Array.from(form.querySelectorAll(`[${attribute}]`)) as HTMLElement[];
  for (const control of controls) {
    const key = control.getAttribute(attribute) ?? "";
    if (!key) continue;
    if (
      control.tagName === "INPUT" &&
      control.getAttribute("type") === "checkbox"
    ) {
      write(key, Boolean((control as HTMLInputElement).checked));
      continue;
    }
    if (
      control.tagName === "INPUT" ||
      control.tagName === "SELECT" ||
      control.tagName === "TEXTAREA"
    ) {
      write(
        key,
        String(
          (control as HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement).value ?? "",
        ),
      );
    }
  }
  return values;
}

/** Rebuild minimal action field definitions from rendered guided-action controls. */
export function inferVerticalActionFields(
  form: { querySelectorAll(selector: string): ArrayLike<Element> },
): VerticalActionField[] {
  const fields: VerticalActionField[] = [];
  const controls = Array.from(form.querySelectorAll("[data-vertical-field]")) as HTMLElement[];
  for (const control of controls) {
    const key = control.getAttribute("data-vertical-field") ?? "";
    if (!key) continue;
    const rawKind = control.getAttribute("data-kind") ?? "string";
    const kind = (["bool", "string", "enum", "number"].includes(rawKind)
      ? rawKind
      : "string") as VerticalActionField["kind"];
    const options = kind === "enum"
      ? Array.from(control.querySelectorAll<HTMLOptionElement>("option"))
          .map((option) => String(option.value ?? option.getAttribute("value") ?? ""))
          .filter(Boolean)
      : [];
    const readNumber = (attribute: string): number | undefined => {
      const raw = control.getAttribute(attribute);
      if (raw === null || raw.trim() === "") return undefined;
      const value = Number(raw);
      return Number.isFinite(value) ? value : undefined;
    };
    const field: VerticalActionField = {
      key,
      label: key,
      kind,
      description: "",
      required: control.getAttribute("data-required") === "true",
      options,
    };
    const min = readNumber("data-min");
    const max = readNumber("data-max");
    const minLength = readNumber("data-min-length");
    const maxLength = readNumber("data-max-length");
    if (min !== undefined) field.min = min;
    if (max !== undefined) field.max = max;
    if (minLength !== undefined) field.minLength = minLength;
    if (maxLength !== undefined) field.maxLength = maxLength;
    fields.push(field);
  }
  return fields;
}

export const VERTICAL_LIMITS = {
  statusPillPayloadBytes: MAX_STATUS_PILL_PAYLOAD_BYTES,
  settingsPayloadBytes: MAX_PACK_SETTINGS_PAYLOAD_BYTES,
} as const;
