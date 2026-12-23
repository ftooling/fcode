// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
import { t } from "../i18n";
import { escapeHtml, modelWithEffort, workspaceName } from "../lib/format";
import { state, stripEffort } from "../state/store";
import type { OrchestratorMode, UiState } from "../state/types";

export interface SlashCommand {
  command: string;
  cmd: string;
  name: string;
  label: string;
  id: string;
  description: string;
  desc: string;
  hint: string;
  help: string;
  args: string;
  cwd: string;
  workspace: string;
}

function recordOf(value: unknown): Record<string, unknown> {
  return value && typeof value === "object"
    ? (value as Record<string, unknown>)
    : {};
}

function firstText(record: Record<string, unknown>, keys: string[]): string {
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "string" && value.length > 0) {
      return value;
    }
    if (typeof value === "number" && Number.isFinite(value)) {
      return String(value);
    }
  }
  return "";
}

export function slashCommands(cwd: string): SlashCommand[] {
  const workspace = cwd ? workspaceName(cwd) : "";
  const make = (
    command: string,
    description: string,
    args = "",
  ): SlashCommand => ({
    command,
    cmd: command,
    name: command,
    label: command,
    id: command.replace(/^\//, ""),
    description,
    desc: description,
    hint: description,
    help: description,
    args,
    cwd,
    workspace,
  });

  const builtin = [
    make(
      "/help",
      workspace
        ? `${t("composer.slash.help")} (${workspace})`
        : t("composer.slash.help"),
    ),
    make("/model", t("composer.slash.model"), " [model]"),
    make("/plan", t("composer.slash.plan")),
    make("/ask", t("composer.slash.ask"), " [question]"),
    make("/auto", t("composer.slash.auto")),
    make("/swarm", t("composer.slash.swarm")),
    make("/automations", t("composer.slash.automations")),
    make("/providers", t("composer.slash.providers")),
    make("/plugins", t("composer.slash.plugins")),
    make("/usage", t("composer.slash.usage")),
    make("/language", t("composer.slash.language")),
    make("/memory", t("composer.slash.memory")),
    make("/undo", t("composer.slash.undo")),
    make("/clear", t("composer.slash.clear")),
    make("/note", t("notes.usage"), " <title>"),
    make("/notes", t("notes.title")),
    make("/panels", t("vertical.slashPanelsDesc")),
    make("/vertical", t("vertical.slashVerticalDesc"), t("vertical.slashVerticalArgs")),
  ];
  const seen = new Set(builtin.map((entry) => entry.command));
  const runtime = (state as any).pluginsRuntime?.commands;
  if (Array.isArray(runtime)) {
    for (const raw of runtime) {
      const name = String(raw?.name ?? "").trim();
      const command = name.startsWith("/") ? name : `/${name}`;
      if (!name || seen.has(command)) continue;
      seen.add(command);
      const plugin = String(raw?.plugin ?? "plugin");
      builtin.push(
        make(
          command,
          `${String(raw?.description ?? "").trim() || t("plugins.tabPlugins")} · ${plugin}`,
          " [args]",
        ),
      );
    }
  }
  const packs = Array.isArray((state as any).verticalPacks) ? (state as any).verticalPacks : [];
  for (const pack of packs) {
    const modes = Array.isArray(pack?.modes) ? pack.modes : [];
    for (const mode of modes) {
      const command = String(mode?.slash_command ?? "").trim();
      if (!command || seen.has(command)) continue;
      seen.add(command);
      builtin.push(make(command, `${String(mode?.description ?? mode?.label ?? "").trim()} · ${String(pack?.display_name ?? "")}`));
    }
  }
  return builtin;
}

function formatSize(value: unknown): string {
  const size =
    typeof value === "number" && Number.isFinite(value)
      ? value
      : typeof value === "string" && value.trim()
        ? Number(value)
        : Number.NaN;
  if (!Number.isFinite(size)) {
    return "";
  }
  if (size < 1024) {
    return `${size} B`;
  }
  const kilobytes = size / 1024;
  return `${Number.isInteger(kilobytes) ? kilobytes : kilobytes.toFixed(1)} KB`;
}

function attachmentPreviewSource(
  record: Record<string, unknown>,
  isImage: boolean,
): string {
  if (!isImage) return "";
  const mimeRaw = firstText(record, ["mimeType", "mime_type", "mime"]);
  const mime = mimeRaw.includes("/") ? mimeRaw : "image/png";
  const dataBase64 = firstText(record, [
    "dataBase64",
    "data_base64",
    "base64",
  ]);
  if (dataBase64) {
    return `data:${mime.startsWith("image/") ? mime : "image/png"};base64,${dataBase64}`;
  }
  const direct = firstText(record, [
    "previewUrl",
    "preview_url",
    "url",
    "uri",
    "path",
  ]);
  return /^(?:data:image\/|blob:|https?:\/\/)/i.test(direct) ? direct : "";
}

export function renderAttachmentsMarkup(state: UiState): string {
  const record = recordOf(state);
  const attachmentsRaw =
    record.attachments ?? record.files ?? record.attachmentList;
  if (!Array.isArray(attachmentsRaw) || attachmentsRaw.length === 0) {
    return "";
  }

  const chips = attachmentsRaw
    .map((item, index) => {
      const itemRecord = recordOf(item);
      const id =
        firstText(itemRecord, ["id", "attachmentId", "fileId"]) ||
        String(index);
      const pathText = firstText(itemRecord, ["path", "url", "uri"]);
      const nameFromPath =
        pathText && !/^data:/i.test(pathText)
          ? pathText.split(/[\\/]/).filter((part) => part.length > 0).pop()
          : "";
      const name =
        firstText(itemRecord, [
          "name",
          "filename",
          "fileName",
          "title",
          "label",
        ]) ||
        nameFromPath ||
        (typeof item === "string" ? item : t("composer.attachmentFallback"));
      const size = formatSize(
        itemRecord.size ?? itemRecord.sizeBytes ?? itemRecord.size_bytes,
      );
      const kind = firstText(itemRecord, [
        "kind",
        "type",
        "mime",
        "mimeType",
        "mime_type",
      ]);
      const width = Number(itemRecord.width);
      const height = Number(itemRecord.height);
      const isImage =
        itemRecord.kind === "image" ||
        kind.toLowerCase().startsWith("image");
      const src = attachmentPreviewSource(itemRecord, isImage);
      const dimensions =
        Number.isFinite(width) && Number.isFinite(height) && width > 0 && height > 0
          ? `${width}×${height}`
          : "";
      const sizeMarkup = size
        ? `<span class="attachment-size">${escapeHtml(size)}</span>`
        : "";
      const kindMarkup = kind
        ? `<span class="attachment-kind">${escapeHtml(kind)}</span>`
        : "";
      const dimensionsMarkup = dimensions
        ? `<span class="attachment-dimensions">${escapeHtml(dimensions)}</span>`
        : "";
      const thumbMarkup = src
        ? `<img class="attachment-thumb" data-image-preview="1" src="${escapeHtml(src)}" alt="${escapeHtml(name)}" title="${escapeHtml(t("chat.previewImage", { name }))}" loading="lazy" />`
        : "";
      return `<span class="attachment-chip chip${isImage ? " attachment-image" : ""}" data-attachment-id="${escapeHtml(id)}" data-id="${escapeHtml(id)}" role="listitem">${thumbMarkup}<span class="attachment-details"><span class="attachment-name">${escapeHtml(name)}</span><span class="attachment-meta">${dimensionsMarkup}${kindMarkup}${sizeMarkup}</span></span><button type="button" class="attachment-remove" data-attachment-remove="${escapeHtml(id)}" data-action="remove-attachment" data-id="${escapeHtml(id)}" aria-label="${escapeHtml(t("composer.context.remove", { name }))}" style="min-width:28px">×</button></span>`;
    })
    .join("");

  return `<div class="attachments-list attachments-bar" role="list">${chips}</div>`;
}

function queueChipMarkup(id: string, text: string, mode: "steer" | "follow-up"): string {
  const escapedId = escapeHtml(id);
  const modeLabel = mode === "steer" ? t("composer.steer") : t("composer.followUp");
  const sendNow = escapeHtml(t("composer.sendNow"));
  const edit = escapeHtml(t("composer.editQueued"));
  const cancel = escapeHtml(t("composer.cancelQueued"));
  const preview = escapeHtml(t("composer.previewQueued"));
  return `<div class="queue-chip queued-prompt" data-queue-id="${escapedId}" data-id="${escapedId}" data-mode="${mode}"><span class="queue-mode queue-kind mode-${mode}" title="${escapeHtml(modeLabel)}">${escapeHtml(modeLabel)}</span><button type="button" class="queue-chip-text queue-text queue-prompt-text" data-queue-preview="${escapedId}" data-id="${escapedId}" title="${preview}" aria-label="${preview}">${escapeHtml(text)}</button><button type="button" class="queue-action queue-send-now queue-promote" data-queue-send-now="${escapedId}" data-queue-promote="${escapedId}" data-action="queue-send-now" data-id="${escapedId}" title="${sendNow}">${sendNow}</button><button type="button" class="queue-action queue-edit" data-queue-edit="${escapedId}" data-action="queue-edit" data-id="${escapedId}" title="${edit}">${edit}</button><button type="button" class="queue-action queue-remove" data-queue-remove="${escapedId}" data-action="queue-remove" data-id="${escapedId}" title="${cancel}" aria-label="${cancel}">${cancel}</button></div>`;
}

export function renderQueueMarkup(state: UiState): string {
  const queuedPrompts = Array.isArray(state.queuedPrompts)
    ? state.queuedPrompts
    : [];
  if (!(queuedPrompts.length > 0)) {
    return "";
  }

  const chips = queuedPrompts
    .map((item, index) => {
      if (typeof item === "string") {
        return queueChipMarkup(String(index), item, "follow-up");
      }
      const itemRecord = recordOf(item);
      const id =
        firstText(itemRecord, ["id", "queueId", "promptId"]) || String(index);
      const text =
        firstText(itemRecord, [
          "text",
          "prompt",
          "content",
          "value",
          "message",
          "body",
        ]) || "";
      const modeRaw =
        firstText(itemRecord, ["mode", "kind", "type"]) ||
        (itemRecord.steer === true || itemRecord.priority === "steer"
          ? "steer"
          : "follow-up");
      const mode = modeRaw.toLowerCase().includes("steer")
        ? "steer"
        : "follow-up";
      return queueChipMarkup(id, text, mode);
    })
    .join("");

  return `<div class="queue-bar" aria-label="${escapeHtml(t("composer.queueLabel"))}">${chips}</div>`;
}

interface NormalizedModel {
  route: string;
  provider: string;
  ready: boolean;
  selected: boolean;
  effort: string;
  free: boolean;
  local: boolean;
}

function modelRouteOf(record: Record<string, unknown>): string {
  return firstText(record, [
    "route",
    "modelRoute",
    "fullRoute",
    "id",
    "modelId",
    "model",
    "name",
    "label",
  ]);
}

function providerOf(
  record: Record<string, unknown>,
  route: string,
): string {
  const explicit = firstText(record, [
    "provider",
    "providerName",
    "providerId",
    "vendor",
    "group",
    "category",
  ]);
  if (explicit) {
    return explicit;
  }
  const slashIndex = route.indexOf("/");
  if (slashIndex > 0) {
    return route.slice(0, slashIndex);
  }
  return t("composer.modelsFallback");
}

function modelIsReady(record: Record<string, unknown>): boolean {
  if (
    record.ready === true ||
    record.isReady === true ||
    record.available === true ||
    record.isAvailable === true
  ) {
    return true;
  }
  const status = firstText(record, ["status", "state", "readiness"]);
  const normalized = status.toLowerCase();
  return normalized === "ready" || normalized === "available" || normalized === "online";
}

function modelEffortOf(record: Record<string, unknown>, route: string): string {
  const effortRaw =
    record.effort ?? record.reasoningEffort ?? record.thinkingEffort;
  if (typeof effortRaw === "string" && effortRaw.length > 0) {
    return effortRaw;
  }
  if (typeof effortRaw === "number" && Number.isFinite(effortRaw)) {
    return String(effortRaw);
  }
  const effortsRaw =
    record.efforts ??
    record.effortOptions ??
    record.reasoningEfforts ??
    record.supportedEfforts;
  if (Array.isArray(effortsRaw)) {
    for (const effort of effortsRaw) {
      if (typeof effort === "string" && effort.length > 0) {
        return effort;
      }
      if (typeof effort === "number" && Number.isFinite(effort)) {
        return String(effort);
      }
    }
  }
  if (
    effortRaw === true ||
    record.supportsEffort === true ||
    record.supportsReasoningEffort === true ||
    record.supportsReasoning === true
  ) {
    return route && modelWithEffort(route, "") === route ? t("model.effort") : t("model.effort");
  }
  return "";
}

function selectedRouteOf(record: Record<string, unknown>): string {
  return firstText(record, [
    "selectedModelRoute",
    "selectedModel",
    "currentModelRoute",
    "currentModel",
    "activeModelRoute",
    "activeModel",
    "modelRoute",
    "route",
    "model",
  ]);
}

function orchestratorModeOf(
  record: Record<string, unknown>,
): OrchestratorMode {
  const raw =
    firstText(record, [
      "orchestratorMode",
      "orchestrator_mode",
      "routingMode",
      "routing_mode",
      "orchestrator",
      "mode",
    ]) || "auto";
  return raw.toLowerCase().includes("manual") ? "manual" : "auto";
}

export function renderModelMenuMarkup(
  state: UiState,
  query?: string,
): string {
  const record = recordOf(state);
  const orchestratorMode = orchestratorModeOf(record);
  const isAuto = orchestratorMode === "auto";
  const orchestratorBar = `<div class="orchestrator-bar" role="group" aria-label="${escapeHtml(t("model.orchestrator"))}"><span class="orchestrator-bar-label">${escapeHtml(t("model.orchestrator"))}</span><button type="button" class="orchestrator-option${isAuto ? " is-active active selected" : ""}" data-orchestrator-mode="auto" aria-pressed="${isAuto}">${escapeHtml(t("model.orchestrator.auto"))}</button><button type="button" class="orchestrator-option${!isAuto ? " is-active active selected" : ""}" data-orchestrator-mode="manual" aria-pressed="${!isAuto}">${escapeHtml(t("composer.manual"))}</button><span class="orchestrator-badge routing-badge">${escapeHtml(isAuto ? t("composer.autoRouting") : t("composer.manualRouting"))}</span></div>`;

  const modelsRaw = Array.isArray(record.models) ? record.models : [];
  const selectedRoute = selectedRouteOf(record);
  const normalizedQuery = (query ?? "").trim().toLowerCase();

  const models: NormalizedModel[] = [];
  for (const item of modelsRaw) {
    const modelRecord = recordOf(item);
    const route = modelRouteOf(modelRecord);
    if (!route) {
      continue;
    }
    const provider = providerOf(modelRecord, route);
    const searchableName = firstText(modelRecord, [
      "name",
      "label",
      "title",
      "displayName",
    ]);
    if (
      normalizedQuery &&
      !route.toLowerCase().includes(normalizedQuery) &&
      !provider.toLowerCase().includes(normalizedQuery) &&
      !searchableName.toLowerCase().includes(normalizedQuery)
    ) {
      continue;
    }
    const flaggedSelected =
      modelRecord.selected === true ||
      modelRecord.isSelected === true ||
      modelRecord.active === true ||
      modelRecord.isActive === true ||
      modelRecord.current === true ||
      modelRecord.isCurrent === true;
    const routeSelected =
      selectedRoute.length > 0 &&
      (route === selectedRoute ||
        stripEffort(route) === stripEffort(selectedRoute));
    models.push({
      route,
      provider,
      ready: modelIsReady(modelRecord),
      selected: flaggedSelected || routeSelected,
      effort: modelEffortOf(modelRecord, route),
      free: modelRecord.free === true || modelRecord.isFree === true,
      local:
        modelRecord.local === true ||
        modelRecord.isLocal === true ||
        provider.toLowerCase().includes("local"),
    });
  }

  if (models.length === 0) {
    const emptyLabel = normalizedQuery
      ? t("composer.noModelMatch")
      : t("composer.noModelsAvailable");
    return `${orchestratorBar}<div class="model-empty empty-state">${escapeHtml(emptyLabel)}</div>`;
  }

  const groups = new Map<string, NormalizedModel[]>();
  for (const model of models) {
    const existing = groups.get(model.provider);
    if (existing) {
      existing.push(model);
    } else {
      groups.set(model.provider, [model]);
    }
  }

  const groupsMarkup = [...groups.entries()]
    .map(([provider, providerModels]) => {
      const rowsMarkup = providerModels
        .map((model) => {
          const badges: string[] = [];
          if (model.selected) {
            badges.push(`<span class="badge ready">${escapeHtml(t("composer.activeBadge"))}</span>`);
          }
          if (!model.ready) {
            badges.push(`<span class="badge">${escapeHtml(t("status.offline"))}</span>`);
          }
          const rowClasses = [
            "model-row",
            model.selected ? "active" : "",
          ]
            .filter((className) => className.length > 0)
            .join(" ");
          const dotClasses = model.ready ? "model-dot ready" : "model-dot";
          return `<button type="button" role="menuitem" class="${rowClasses}" data-model="${escapeHtml(model.route)}" ${model.ready ? "" : "disabled"}><span class="${dotClasses}" aria-hidden="true"></span><span class="model-route">${escapeHtml(model.route)}</span><span class="model-badges">${badges.join("")}</span></button>`;
        })
        .join("");
      return `<div class="model-group" data-provider="${escapeHtml(provider)}"><div class="model-group-title">${escapeHtml(provider)}</div>${rowsMarkup}</div>`;
    })
    .join("");

  return `${orchestratorBar}${groupsMarkup}`;
}
