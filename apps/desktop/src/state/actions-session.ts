// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Session lifecycle, event journal, prompting, slash dispatch, approvals,
//! undo and swarm actions.

import { apiDelete, apiGet, apiPost, describeError, openSseStream } from "../api/client";
import type { ApprovalDecision } from "../components/approval";
import { parseDiff } from "../components/chat";
import { t } from "../i18n";
import { pushPromptHistory } from "../lib/composer-history";
import { formatId, humanStatus, modelWithEffort, normalizeVerificationStatus, parseVerificationChecks, statusClass, workspaceName, type Json } from "../lib/format";
import { parseMentionPaths } from "../lib/mentions";
import {
  selectionQueue,
  type SelectionContext,
  type SelectionScope,
  type SelectionTaskOptions,
} from "../lib/selection-queue";
import { buildTranscriptMarkdown } from "../lib/session-transcript";
import {
  activateVertical,
  addSessionNote,
  applyVerticalAccent,
  loadSessionNotes,
  loadSessionVertical,
  loadVerticalPanels,
  loadVerticalSettings,
  loadVerticalStatusPills,
  loadVerticals,
} from "./actions-vertical";
import {
  clearStreamingDeltas,
  dequeuePrompt,
  enqueuePrompt,
  finalizeStreamTurn,
  flushStreamingDeltas as flushStoreStreamingDeltas,
  provisionalStreamingTurn,
  queueAssistantDelta,
  removeQueuedPrompt,
  setBaseModel,
  state,
  streamingBufferTurn,
} from "./store";
import { el, hooks, pushSystemNote, syncWindowTitle } from "./actions-context";
import { handleSettingsSlash, patchSettings, refreshCatalog } from "./actions-settings";
import { handleWorkspaceSlash } from "./actions-workspace";
import type { Attachment, MessageImageView, PermissionMode, ToolView, UiState, VerificationCheckView } from "./types";

const ACTIVE_SESSION_STORAGE = "fcode-active-session";

function persistActiveSession(id: string | null): void {
  try {
    if (id) localStorage.setItem(ACTIVE_SESSION_STORAGE, id);
    else localStorage.removeItem(ACTIVE_SESSION_STORAGE);
  } catch {
    // Storage can be unavailable in hardened webviews.
  }
}

let closeSse: (() => void) | null = null;
let createInFlight: Promise<string | null> | null = null;
/** Serializes prompt submission so rapid double-submit cannot race the daemon. */
let submitInFlight = false;
let queueDrainTimer: ReturnType<typeof setTimeout> | null = null;
let queueDrainSession: string | null = null;
/** Sessions whose busy-retry timer fired while another session was selected. */
const deferredBusyRetrySessions = new Set<string>();
/** Set when the user requests Stop; the current turn must not auto-drain the queue. */
let stopRequested = false;
/** One explicit Send-now steer may dispatch after its own cancellation settles. */
let pendingSteerDispatch = false;
/** Last repository cwd successfully bound in the daemon per session. */
const activeRepoBySession = new Map<string, string>();
/** Serializes repository cwd synchronization per session. */
const repoSyncInFlight = new Map<string, Promise<void>>();
/** Bumped when daemon restart/reconnect invalidates cached confirmations. */
let repoConfirmationEpoch = 0;

/** Clear cached repository confirmations after daemon restart or reconnect. */
export function invalidateActiveRepoConfirmations(): void {
  repoConfirmationEpoch += 1;
  activeRepoBySession.clear();
}
/** Images captured for the in-flight prompt; attached to the matching user event. */
let pendingUserImages: MessageImageView[] = [];
let pendingUserPromptText = "";
/**
 * Ends the turn the provisional bubble is streaming. The durable event either
 * names its own turn or, for an error, ends exactly the turn in flight.
 */
function closeProvisionalTurn(data?: Json): void {
  const namedTurn = String(data?.turn_id ?? "");
  if (namedTurn) finalizeStreamTurn(namedTurn);
  // Deltas buffered but never flushed still name their turn: finalize it too,
  // or a straggler delta reopens the bubble after this cleanup discarded the
  // only reference to that turn.
  const bufferedTurn = streamingBufferTurn();
  if (bufferedTurn) finalizeStreamTurn(bufferedTurn);
  const streamedTurn = provisionalStreamingTurn();
  if (streamedTurn) finalizeStreamTurn(streamedTurn);
}

/**
 * Drops the provisional streaming bubble and its buffered deltas.
 *
 * A bubble that already carries tool rows keeps them: those rows came from
 * applied journal events whose sequence numbers are consumed, so polling will
 * never deliver them again. Only the unproven provisional content is removed.
 */
function clearProvisionalStreaming(removeMessage: boolean): void {
  clearStreamingDeltas();
  const last = state.messages.at(-1);
  if (!last?.streaming) return;
  if (removeMessage && last.tools.length === 0) {
    state.messages.pop();
    return;
  }
  last.text = "";
  delete last.reasoning;
  delete last.streaming;
}

/** Flush buffered assistant deltas into the provisional assistant message. */
export function flushStreamingDeltas(): void {
  flushStoreStreamingDeltas();
}

/** Buffer one live assistant delta for the active session. */
export function applyStreamDelta(payload: Json): void {
  const reasoning = payload?.reasoning;
  queueAssistantDelta(
    String(payload?.session_id ?? ""),
    String(payload?.text ?? ""),
    typeof reasoning === "string" ? reasoning : "",
    String(payload?.turn_id ?? ""),
  );
}

/** Route one SSE payload from the session stream to durable events or deltas. */
export function applyStreamPayload(sessionId: string, payload: Json): void {
  if (state.session !== sessionId) return;
  if (!payload || typeof payload !== "object") return;
  if (payload.kind && typeof payload.kind === "object" && "seq" in payload) {
    applyEvents([payload]);
    return;
  }
  if ("session_id" in payload && ("text" in payload || "reasoning" in payload)) {
    applyStreamDelta(payload);
  }
}

/** Prompt sent by the Continue action; resets the per-turn step budget. */
export const CONTINUE_PROMPT =
  "Continue from where you paused. Re-check the current state and continue the task without repeating completed work.";

/**
 * Localize the stable English spend-cap failure produced by the core engine
 * (`session spend cap reached ($X.XXXX >= $Y.YYYY)`), which crosses the HTTP
 * boundary as plain text. Returns `null` for every other failure so callers
 * keep their existing message.
 */
export function localizeSpendCapError(message: string): string | null {
  const match = /(session|turn) spend cap reached \(\$([\d.]+) >= \$([\d.]+)\)/.exec(message);
  if (!match) return null;
  const key = match[1] === "session" ? "error.sessionCapReached" : "error.turnCapReached";
  return t(key, { spent: `$${match[2]}`, cap: `$${match[3]}` });
}

function verificationStatusLabel(status: unknown): string {
  switch (normalizeVerificationStatus(status)) {
    case "passed":
      return t("verification.passed");
    case "failed":
      return t("verification.failed");
    default:
      return t("verification.notChecked");
  }
}

/**
 * Normalize CRLF and lone CR line endings to LF exactly like `renderMarkdown`
 * does, so the fence scanner and the rendered output agree on line starts.
 * Without this a lone CR hides an embedded fence from the length scan and the
 * wrapper can close early, letting the payload render as live Markdown.
 */
function normalizeLineEndings(content: string): string {
  return content.replace(/\r\n?/g, "\n");
}

function fenceRunLength(content: string, marker: "`" | "~"): number {
  const re = new RegExp(`(?:^|\\n)\\s{0,3}(${marker}{3,})`, "g");
  let max = 0;
  for (const match of normalizeLineEndings(content).matchAll(re)) {
    const len = match[1]?.length ?? 0;
    if (len > max) max = len;
  }
  return max;
}

export function fencedLiteralBlock(content: string): string {
  const text = normalizeLineEndings(content);
  const backticks = fenceRunLength(text, "`");
  const tildes = fenceRunLength(text, "~");
  const marker: "`" | "~" = backticks <= tildes ? "`" : "~";
  const minLen = (marker === "`" ? backticks : tildes) + 1;
  const fence = marker.repeat(Math.max(3, minLen));
  return `${fence}text\n${text}\n${fence}`;
}

function verificationNote(
  status: string,
  checks: VerificationCheckView[],
  attempt = 1,
  maxAttempts = attempt,
): string {
  const label = verificationStatusLabel(status);
  const header = status === "not_checked"
    ? `${t("verification.label")} · ${label}`
    : `${t("verification.label")} · ${label} (${attempt}/${maxAttempts})`;
  const blocks = [header];
  for (const check of checks) {
    const command = check.args.length
      ? `${check.program} ${check.args.join(" ")}`
      : check.program;
    let block = `${check.passed ? "✓" : "✗"} ${check.name} · ${command} (${check.durationMs} ms)`;
    if (!check.passed && check.output.trim()) {
      const lines = check.output.trim().split(/\r?\n/).slice(0, 3).map((line) => line.trim());
      block += `\n${lines.join("\n")}`;
    }
    blocks.push(fencedLiteralBlock(block));
  }
  return blocks.join("\n");
}

function pushSystemNoteKeepingStreamTail(text: string): void {
  const last = state.messages.at(-1);
  if (last?.role === "assistant" && last.streaming) {
    state.messages.splice(state.messages.length - 1, 0, {
      role: "system",
      text,
      tools: [],
    });
    return;
  }
  pushSystemNote(text);
}

function applyVerificationFields(source: Json, options: { clearMissingChecks?: boolean } = {}): void {
  const status = source.verification_status ?? source.verificationStatus;
  if (status !== undefined) {
    state.verificationStatus = normalizeVerificationStatus(status);
  }
  const checks = source.verification_checks ?? source.verificationChecks;
  if (checks !== undefined) {
    state.verificationChecks = parseVerificationChecks(checks);
  } else if (options.clearMissingChecks && status !== undefined) {
    state.verificationChecks = [];
  }
}

function markPendingToolsSettled(output: string): void {
  for (const message of state.messages) {
    for (const tool of message.tools) {
      if (tool.ok === undefined) {
        tool.ok = false;
        tool.output = output;
      }
    }
  }
}

export function applyEvents(incoming: Json[]): void {
  for (const event of incoming) {
    const seq = Number(event.seq ?? state.lastSeq);
    if (seq <= state.lastSeq) continue;
    state.lastSeq = seq;
    state.events.push(event);
    const kind = event.kind?.type;
    const data = event.kind?.data ?? {};
    switch (kind) {
      case "session_started":
        state.title = data.title ?? state.title;
        if (data.model) setBaseModel(String(data.model));
        state.cwd = data.cwd ?? state.cwd;
        syncWindowTitle();
        break;
      case "session_renamed": {
        const title = String(data.title ?? "").trim();
        if (title) {
          state.title = title;
          if (state.session) {
            state.sessions = state.sessions.map((row) =>
              row.id === state.session ? { ...row, title } : row,
            );
          }
        }
        syncWindowTitle();
        break;
      }
      case "user_message": {
        const lastStreaming = state.messages.at(-1);
        if (lastStreaming?.streaming) delete lastStreaming.streaming;
        clearStreamingDeltas();
        const text = String(data.text ?? "");
        const attachImages =
          pendingUserImages.length > 0 &&
          (pendingUserPromptText === text || pendingUserPromptText.trim() === text.trim());
        const images = attachImages ? pendingUserImages : undefined;
        if (attachImages) {
          pendingUserImages = [];
          pendingUserPromptText = "";
        }
        state.messages.push({ role: "user", text, tools: [], images });
        state.verificationStatus = "not_checked";
        state.verificationChecks = [];
        break;
      }
      case "assistant_message": {
        // The provisional bubble may only be replaced by the durable message of
        // the turn it streams; a message for another turn never overwrites it.
        const provisionalTurn = provisionalStreamingTurn();
        const turnId = String(data.turn_id ?? "");
        const sameTurn = !turnId || !provisionalTurn || provisionalTurn === turnId;
        clearStreamingDeltas();
        if (turnId) finalizeStreamTurn(turnId);
        const usage = data.usage
          ? `${data.usage.input_tokens ?? 0} in · ${data.usage.output_tokens ?? 0} out`
          : undefined;
        const message = {
          role: "assistant" as const,
          text: String(data.text ?? ""),
          reasoning: data.reasoning,
          tools: [] as ToolView[],
          model: data.model,
          usage,
        };
        const last = state.messages.at(-1);
        let target =
          last?.role === "assistant" &&
          (last.text === "" || (last.streaming && sameTurn))
            ? last
            : undefined;
        if (!target && sameTurn) {
          // An intervening system note must never strand the turn's earlier
          // provisional bubble with its streaming marker still set.
          for (let index = state.messages.length - 1; index >= 0; index -= 1) {
            const candidate = state.messages[index];
            if (candidate.role === "assistant" && candidate.streaming) {
              target = candidate;
              break;
            }
          }
        }
        if (target) {
          Object.assign(target, message, { tools: target.tools });
          delete target.streaming;
          for (const candidate of state.messages) {
            if (candidate.role === "assistant" && candidate.streaming) {
              delete candidate.streaming;
            }
          }
        } else {
          state.messages.push(message);
        }
        break;
      }
      case "tool_call_requested": {
        const args = data.arguments ?? {};
        const target = String(args.path ?? args.query ?? args.program ?? args.name ?? "");
        let message = state.messages.at(-1);
        if (!message || message.role !== "assistant") {
          message = { role: "assistant", text: "", tools: [] };
          state.messages.push(message);
        }
        message.tools.push({
          callId: String(data.call_id ?? ""),
          tool: String(data.tool ?? "tool"),
          target,
          output: "",
        });
        break;
      }
      case "tool_call_completed": {
        const output = String(data.output ?? "");
        for (const message of [...state.messages].reverse()) {
          const tool = [...message.tools]
            .reverse()
            .find((item) => item.callId === String(data.call_id ?? ""));
          if (tool) {
            tool.ok = Boolean(data.ok);
            tool.output = output;
            if (tool.tool === "edit_file" || tool.tool === "write_file") {
              state.diff = parseDiff(output);
              state.diffCall = tool.callId;
              state.diffPath = tool.target;
            }
            break;
          }
        }
        break;
      }
      case "model_changed": {
        const from = String(data.from ?? "");
        const to = String(data.to ?? state.model);
        setBaseModel(to);
        // Only real model ID changes produce a timeline note; permission-mode
        // changes and repeated selections must never emit `model switched · X → X`.
        if (from !== to) pushSystemNote(`model switched · ${from} → ${to}`);
        break;
      }
      case "session_branched":
        pushSystemNote(`branched from ${formatId(data.parent)}`);
        break;
      case "notice": {
        const text = String(data.text ?? "");
        if (text.trim()) pushSystemNote(text);
        break;
      }
      case "turn_cancelled": {
        // Only the bubble of the turn this event names may be cleared: a steer
        // can already be streaming a newer turn whose bubble must survive.
        const closedTurn = String(data.turn_id ?? "");
        const streamedTurn = provisionalStreamingTurn();
        closeProvisionalTurn(data);
        if (!closedTurn || !streamedTurn || streamedTurn === closedTurn) {
          clearProvisionalStreaming(true);
        }
        markPendingToolsSettled("cancelled");
        state.sessionStatus = "idle";
        state.messages.push({
          role: "system",
          text: t("chat.turnCancelled"),
          tools: [],
        });
        break;
      }
      case "provider_retry": {
        const attempt = Number(data.attempt ?? 1);
        const maxAttempts = Number(data.max_attempts ?? attempt);
        const delaySeconds = Number(data.delay_ms ?? 0) / 1000;
        const reason = String(data.reason ?? "provider error");
        const note = {
          role: "system" as const,
          text: `retrying in ${delaySeconds.toFixed(1)}s (attempt ${attempt}/${maxAttempts}): ${reason}`,
          tools: [] as ToolView[],
        };
        // Keep the retry note outside the assistant bubble sequence so the
        // open provisional bubble stays last and its final message settles it.
        const last = state.messages.at(-1);
        if (last?.role === "assistant" && last.streaming) {
          state.messages.splice(state.messages.length - 1, 0, note);
        } else {
          state.messages.push(note);
        }
        break;
      }
      case "turn_paused": {
        const pausedTurn = String(data.turn_id ?? "");
        const streamedTurn = provisionalStreamingTurn();
        closeProvisionalTurn(data);
        if (!pausedTurn || !streamedTurn || streamedTurn === pausedTurn) {
          clearProvisionalStreaming(false);
        }
        markPendingToolsSettled("paused at step limit");
        state.sessionStatus = "idle";
        state.messages.push({
          role: "paused",
          text: "",
          tools: [],
          pauseReason: String(data.reason ?? "max_steps_reached"),
          stepLimit: Number(data.step_limit ?? 0),
        });
        break;
      }
      case "verification_completed": {
        const status = normalizeVerificationStatus(data.status);
        const checks = parseVerificationChecks(data.checks);
        state.verificationStatus = status;
        state.verificationChecks = checks;
        const attempt = Math.max(1, Number(data.attempt ?? 1));
        const maxAttempts = Math.max(attempt, Number(data.max_attempts ?? attempt));
        pushSystemNoteKeepingStreamTail(
          verificationNote(status, checks, attempt, maxAttempts),
        );
        break;
      }
      case "error": {
        // An error carries no turn id, so the turn being streamed is the one
        // this error ended. Closing it stops a straggler delta reopening text.
        closeProvisionalTurn();
        clearProvisionalStreaming(true);
        markPendingToolsSettled("failed before completion");
        const error = data.error ?? {};
        const details = JSON.stringify(error, null, 2);
        const raw = String(error.message ?? "agent error");
        state.messages.push({
          role: "error",
          text: localizeSpendCapError(raw) ?? raw,
          tools: [],
          errorCode: String(error.code ?? ""),
          details,
        });
        break;
      }
      case "approval_requested":
        state.approval = {
          approval_id: String(data.approval_id ?? ""),
          kind: String(data.kind ?? "other"),
          summary: String(data.summary ?? ""),
          arguments: data.arguments ?? {},
          state: "pending",
        };
        state.sessionStatus = "awaiting_approval";
        state.approvalInspect = false;
        break;
      case "approval_resolved":
        if (state.approval && String(state.approval.approval_id) === String(data.approval_id ?? "")) {
          state.approval.state =
            data.decision === "approve"
              ? "approved"
              : data.decision === "approve_for_session"
                ? "approved_for_session"
                : "denied";
        }
        if (state.sessionStatus === "awaiting_approval") {
          state.sessionStatus = state.pending ? "active" : "idle";
        }
        break;
      case "session_ended":
        closeProvisionalTurn();
        clearProvisionalStreaming(false);
        state.sessionStatus = "ended";
        break;
    }
  }
  hooks.renderChat();
  if (state.inspector === "diff") hooks.renderInspector();
}

export async function loadEvents(reset = false): Promise<void> {
  const session = state.session;
  const epoch = state.selectionEpoch;
  if (!session) return;
  if (reset) {
    clearStreamingDeltas();
    state.events = [];
    state.messages = [];
    state.lastSeq = 0;
    state.diff = [];
    state.diffCall = null;
    state.diffPath = null;
    state.verificationStatus = "not_checked";
    state.verificationChecks = [];
  }
  const page = await apiGet<{ events: Json[] }>(
    `/api/v1/sessions/${session}/events?after_seq=${state.lastSeq}&limit=200`,
  );
  if (state.session !== session || state.selectionEpoch !== epoch) return;
  if (page.events?.length) applyEvents(page.events);
  else if (reset) hooks.renderChat();
}

function normalizeWorkspaceBaseline(raw: unknown): UiState["workspaceBaseline"] {
  if (!raw || typeof raw !== "object" || !("git" in (raw as Record<string, unknown>))) {
    return null;
  }
  const baseline = raw as Record<string, unknown>;
  const dirtyFiles = Array.isArray(baseline.dirty_files)
    ? baseline.dirty_files.map((value) => String(value))
    : [];
  return {
    git: Boolean(baseline.git),
    ...(typeof baseline.branch === "string" && baseline.branch
      ? { branch: baseline.branch }
      : {}),
    ...(typeof baseline.head === "string" && baseline.head ? { head: baseline.head } : {}),
    ...(typeof baseline.head_ref === "string" && baseline.head_ref
      ? { head_ref: baseline.head_ref }
      : {}),
    dirty_files: dirtyFiles,
    dirty_paths_truncated: baseline.dirty_paths_truncated === true,
    dirty_state_known: baseline.dirty_state_known !== false,
  };
}

function workspaceBaselineEqual(
  left: UiState["workspaceBaseline"],
  right: UiState["workspaceBaseline"],
): boolean {
  if (left === right) return true;
  if (!left || !right) return !left && !right;
  if (left.git !== right.git) return false;
  if ((left.branch ?? "") !== (right.branch ?? "")) return false;
  if ((left.head ?? "") !== (right.head ?? "")) return false;
  if ((left.head_ref ?? "") !== (right.head_ref ?? "")) return false;
  if ((left.dirty_paths_truncated ?? false) !== (right.dirty_paths_truncated ?? false)) return false;
  if ((left.dirty_state_known ?? true) !== (right.dirty_state_known ?? true)) return false;
  if (left.dirty_files.length !== right.dirty_files.length) return false;
  for (let index = 0; index < left.dirty_files.length; index += 1) {
    if (left.dirty_files[index] !== right.dirty_files[index]) return false;
  }
  return true;
}

export async function loadSessionSummary(): Promise<void> {
  const session = state.session;
  const epoch = state.selectionEpoch;
  if (!session) return;
  const snapshot = await apiGet<Json>(`/api/v1/sessions/${session}`);
  if (state.session !== session || state.selectionEpoch !== epoch) return;
  state.sessionSummary = snapshot.summary ?? snapshot.session?.summary ?? snapshot.session ?? null;
  const nextBaseline = normalizeWorkspaceBaseline((snapshot as { workspace_baseline?: unknown }).workspace_baseline);
  const baselineChanged = !workspaceBaselineEqual(state.workspaceBaseline, nextBaseline);
  state.workspaceBaseline = nextBaseline;
  const summary = state.sessionSummary;
  if (summary) {
    state.title = summary.title ?? state.title;
    state.sessionStatus = summary.status ?? state.sessionStatus;
    if (summary.model) setBaseModel(String(summary.model));
    state.cwd = summary.cwd ?? state.cwd;
    const rawSummarySeq = summary.last_seq ?? summary.lastSeq;
    const summarySeq = rawSummarySeq == null ? null : Number(rawSummarySeq);
    if (summarySeq === null || !Number.isFinite(summarySeq) || summarySeq >= state.lastSeq) {
      applyVerificationFields(summary, { clearMissingChecks: true });
    }
    if (state.sessionStatus === "idle" && !state.pending) {
      markPendingToolsSettled("interrupted");
    }
  }
  // The journal-reconstructed spend is the same total the session cap
  // enforces, so the card can never disagree with the cap.
  try {
    const spend = await apiGet<Json>(`/api/v1/sessions/${session}/spend`);
    if (state.session === session && state.selectionEpoch === epoch) {
      state.sessionSpend = {
        input_tokens: Number(spend.input_tokens ?? 0),
        output_tokens: Number(spend.output_tokens ?? 0),
        cached_input_tokens: Number(spend.cached_input_tokens ?? 0),
        estimated_cost_usd: Number(spend.estimated_cost_usd ?? 0),
      };
    }
  } catch {
    if (state.session === session && state.selectionEpoch === epoch) {
      state.sessionSpend = null;
    }
  }
  const titleEl = el("#session-title");
  if (titleEl) titleEl.textContent = state.title;
  const idEl = el("#session-id");
  if (idEl) {
    // Human-readable chrome only: never leak a raw session UUID (or hex
    // prefix) into the title bar area. Localized on every locale switch.
    const workspace = state.cwd ? workspaceName(state.cwd).trim() : "";
    idEl.textContent = workspace
      ? t("chrome.sessionLabel", { workspace })
      : t("chrome.sessionActive");
  }
  const statusEl = el("#session-status");
  if (statusEl) {
    const label = state.pending ? "active" : humanStatus(state.sessionStatus);
    statusEl.textContent = label;
    statusEl.className = `badge ${statusClass(state.pending ? "active" : state.sessionStatus)}`;
  }
  if (baselineChanged && state.inspector === "diff") {
    hooks.renderInspector();
  }
  hooks.renderChat();
}

export async function loadSwarm(): Promise<void> {
  try {
    const list = await apiGet<{ runs: Json[] }>("/api/v1/swarms");
    state.swarmRuns = list.runs ?? [];
    if (state.swarm?.id) {
      state.swarm = await apiGet<Json>(`/api/v1/swarms/${state.swarm.id}`);
    } else if (state.swarmRuns.length > 0) {
      state.swarm = await apiGet<Json>(`/api/v1/swarms/${state.swarmRuns[0].id}`);
    }
    if (state.inspector === "swarm") hooks.renderInspector();
    if (state.sideTab === "swarm") hooks.renderSidePanel();
    hooks.renderChat();
  } catch {
    // Daemon may be restarting; retry on next cycle.
  }
}

/** Optional per-session runtime fields sent on POST /api/v1/sessions. */
export function sessionCreateOptions(source: UiState = state): Record<string, unknown> {
  const options: Record<string, unknown> = {};
  const runtimeMode = source.sessionRuntimeMode.trim();
  if (runtimeMode) options.runtime_mode = runtimeMode;
  const promptAppend = source.sessionSystemPromptAppend.trim();
  if (promptAppend) options.system_prompt_append = promptAppend;
  if (source.sessionMaxSteps !== null && Number.isFinite(source.sessionMaxSteps) && source.sessionMaxSteps > 0) {
    options.max_steps = Math.max(4, Math.min(512, Math.round(source.sessionMaxSteps)));
  }
  if (source.sessionMaxTokens !== null && Number.isFinite(source.sessionMaxTokens) && source.sessionMaxTokens > 0) {
    options.max_tokens = Math.max(1, Math.min(131072, Math.round(source.sessionMaxTokens)));
  }
  options.trust_mcp = source.sessionTrustMcp;
  if (Array.isArray(source.sessionMcpServers) && source.sessionMcpServers.length > 0) {
    options.mcp_servers = source.sessionMcpServers;
  }
  return options;
}

/** Optional per-turn overrides sent on POST /api/v1/sessions/{id}/prompt. */
export function promptTurnOptions(source: UiState = state): Record<string, unknown> {
  const options: Record<string, unknown> = {};
  if (source.turnMaxSteps !== null && Number.isFinite(source.turnMaxSteps) && source.turnMaxSteps > 0) {
    options.max_steps = Math.max(4, Math.min(512, Math.round(source.turnMaxSteps)));
  }
  if (source.turnMaxTokens !== null && Number.isFinite(source.turnMaxTokens) && source.turnMaxTokens > 0) {
    options.max_tokens = Math.max(1, Math.min(131072, Math.round(source.turnMaxTokens)));
  }
  const model = source.turnModel.trim();
  if (model) options.model = modelWithEffort(model, source.reasoning);
  return options;
}

/** Read live connected MCP servers and tools for the active session. */
export async function refreshSessionMcp(sessionId?: string): Promise<void> {
  const target = (sessionId ?? state.session ?? "").trim();
  if (!target) {
    state.sessionMcp = null;
    if (state.inspector === "snapshot") hooks.renderInspector();
    return;
  }
  try {
    const view = await apiGet<Json>(`/api/v1/sessions/${encodeURIComponent(target)}/mcp`);
    if ((state.session ?? "") === target) state.sessionMcp = view;
  } catch {
    // Keep the last known live view on transient poll failures.
  }
  if (state.inspector === "snapshot") hooks.renderInspector();
}

export interface NewDraftOptions {
  /** Keep the selection epoch unchanged for startup restoration. */
  preserveSelectionEpoch?: boolean;
  /** Startup restoration work may be replaced by a newer user choice. */
  selectionSource?: "user" | "startup";
  /** External cancellation predicate; true means the step was superseded. */
  guard?: () => boolean;
  /** Internal marker for a draft reset already running inside a queue task. */
  fromSelectionTask?: boolean;
}

export interface SwitchSessionOptions {
  /** Startup restoration work may be replaced by a newer user choice. */
  selectionSource?: "user" | "startup";
  /** External cancellation predicate; true means the step was superseded. */
  guard?: () => boolean;
}

function queueOptions(
  scope: SelectionScope | readonly SelectionScope[],
  options: { guard?: () => boolean } = {},
): SelectionTaskOptions {
  return { scope, guard: options.guard };
}

export function newDraft(options: NewDraftOptions = {}): void {
  if (options.guard?.()) return;
  const startup =
    options.selectionSource === "startup" || Boolean(options.preserveSelectionEpoch);
  if (!options.fromSelectionTask && startup && selectionQueue.hasUserTask()) return;
  if (!options.fromSelectionTask && !startup) {
    selectionQueue.noteUserChoice("session");
  }
  applyNewDraft(options);
}

function applyNewDraft(options: NewDraftOptions = {}): void {
  // Any draft action from a secondary page must return to the chat view and
  // resync the sidebar highlight before resetting the transcript.
  hooks.showShellView?.("chat");
  closeSse?.();
  closeSse = null;
  if (!options.preserveSelectionEpoch) state.selectionEpoch += 1;
  state.session = null;
  persistActiveSession(null);
  state.sessionSummary = null;
  state.workspaceBaseline = null;
  state.sessionSpend = null;
  state.sessionMcp = null;
  state.sessionStatus = "idle";
  state.verificationStatus = "not_checked";
  state.verificationChecks = [];
  state.title = "new session";
  pendingUserImages = [];
  pendingUserPromptText = "";
  clearStreamingDeltas();
  state.messages = [];
  state.events = [];
  state.lastSeq = 0;
  state.diff = [];
  state.diffCall = null;
  state.diffPath = null;
  state.approval = null;
  state.approvalInspect = false;
  state.pending = false;
  state.activeVertical = null;
  state.activeVerticalMode = null;
  state.verticalPanelData = {};
  state.sessionNotes = [];
  applyVerticalAccent();
  syncWindowTitle();
  hooks.renderChat();
  hooks.renderInspector();
  hooks.renderSidePanel();
  el<HTMLTextAreaElement>("#prompt")?.focus();
}

/**
 * Bind the selected multi-repo child cwd to the active session.
 *
 * An empty cwd clears the daemon's active_repos entry so selecting the parent
 * workspace root works after a child repo was active. Failures surface a
 * toast and roll the UI selection back to the last daemon-confirmed value.
 */
export async function syncSelectedRepoToDaemon(sessionId = state.session): Promise<void> {
  const targetSession = `${sessionId ?? ""}`.trim();
  if (!targetSession) return;
  // Wait for any in-flight synchronization before trusting the cached binding
  // so a later selection is posted in order after the earlier request settles.
  for (let attempt = 0; attempt < 8; attempt += 1) {
    const pending = repoSyncInFlight.get(targetSession);
    if (!pending) break;
    try {
      await pending;
    } catch {
      // The owner handles and surfaces the request failure.
    }
  }
  if (state.session !== targetSession) return;
  const selected = `${state.selectedRepoPath ?? ""}`.trim();
  const parentSelected = !selected || selected === state.cwd;
  const desired = parentSelected ? "" : selected;
  const previous = activeRepoBySession.get(targetSession);
  if (previous === desired) return;
  const epoch = repoConfirmationEpoch;
  const request = (async () => {
    try {
      await apiPost(`/api/v1/sessions/${encodeURIComponent(targetSession)}/cwd`, {
        cwd: desired,
      });
      if (epoch === repoConfirmationEpoch) {
        activeRepoBySession.set(targetSession, desired);
      }
    } catch (error) {
      if (epoch !== repoConfirmationEpoch || state.session !== targetSession) return;
      hooks.toast(
        t("repos.selectFailed", { error: describeError(error).message }),
      );
      if (previous) {
        state.selectedRepoPath = previous;
      } else {
        const root = state.discoveredRepos.find((repo) => repo.is_root);
        state.selectedRepoPath = root ? String(root.path) : null;
      }
      hooks.renderWorkspaceTabs();
      hooks.renderSidePanel();
      hooks.renderChat();
    }
  })();
  repoSyncInFlight.set(targetSession, request);
  try {
    await request;
  } finally {
    if (repoSyncInFlight.get(targetSession) === request) {
      repoSyncInFlight.delete(targetSession);
    }
  }
}

export async function createSession(
  workspace?: PromptWorkspaceContext,
): Promise<string | null> {
  return await selectionQueue.runUser(queueOptions("session"), (context) =>
    createSessionTask(context, workspace),
  );
}

async function createSessionTask(
  context: SelectionContext,
  workspace?: PromptWorkspaceContext,
): Promise<string | null> {
  if (context.cancelled()) return null;
  // A workspace switch committed after the prompt was queued owns the active
  // UI, daemon environment, and native workspace. Cancel stale creation so all
  // three layers stay on the committed workspace and the prompt can be
  // recovered there instead of pulling them back to the old one.
  if (workspace && promptWorkspaceChanged(workspace)) return null;
  const selectionBeforeCreate = state.selectionEpoch;
  // Create the session in the workspace captured when the prompt was submitted
  // so it matches the same snapshot used for mention resolution.
  const cwd = workspace?.cwd ?? state.cwd;
  const environmentId = workspace?.envId ?? state.activeEnvironmentId;
  const created = await apiPost<Json>("/api/v1/sessions", {
    cwd,
    // `null` lets the daemon derive one clean human title from the first
    // prompt; the old `desktop · <workspace>` label only produced duplicate,
    // mechanical titles in the session list and window chrome.
    title: null,
    prompt: null,
    model: modelWithEffort(state.model, state.reasoning),
    permission: state.permissionMode,
    environment_id: environmentId,
    surface: "desktop",
    ...sessionCreateOptions(state),
  });
  if (context.cancelled() || state.selectionEpoch !== selectionBeforeCreate) return null;
  const sessionId = String(
    created.session?.id ?? created.session?.summary?.id ?? created.summary?.id ?? created.id ?? "",
  ).trim();
  if (!sessionId || sessionId === "undefined") {
    throw new Error("daemon returned no session id");
  }
  const epoch = ++state.selectionEpoch;
  state.session = sessionId;
  persistActiveSession(sessionId);
  await syncSelectedRepoToDaemon(sessionId);
  if (context.cancelled() || state.selectionEpoch !== epoch || state.session !== sessionId) return null;
  clearStreamingDeltas();
  state.events = [];
  state.messages = [];
  state.lastSeq = 0;
  state.verificationStatus = "not_checked";
  state.verificationChecks = [];
  state.approval = null;
  state.sessionMcp = null;
  state.sessionSpend = null;
  if (state.model) {
    try {
      await apiPost(`/api/v1/sessions/${sessionId}/model`, {
        model: modelWithEffort(state.model, state.reasoning),
      });
    } catch {
      // Daemon may validate lazily on prompt.
    }
  }
  if (context.cancelled() || state.selectionEpoch !== epoch || state.session !== sessionId) return null;
  await refreshCatalog();
  if (context.cancelled() || state.selectionEpoch !== epoch || state.session !== sessionId) return null;
  await loadEvents(true);
  if (context.cancelled() || state.selectionEpoch !== epoch || state.session !== sessionId) return null;
  await loadSessionSummary();
  if (context.cancelled() || state.selectionEpoch !== epoch || state.session !== sessionId) return null;
  await refreshSessionMcp(sessionId);
  if (context.cancelled() || state.selectionEpoch !== epoch || state.session !== sessionId) return null;
  await loadSessionNotes(sessionId);
  if (context.cancelled() || state.selectionEpoch !== epoch || state.session !== sessionId) return null;
  await loadSessionVertical(sessionId);
  if (context.cancelled() || state.selectionEpoch !== epoch || state.session !== sessionId) return null;
  attachSessionStream(sessionId);
  return sessionId;
}

export async function ensureSession(
  workspace?: PromptWorkspaceContext,
): Promise<string | null> {
  if (state.session) return state.session;
  if (!createInFlight) {
    state.creating = true;
    createInFlight = createSession(workspace)
      .catch((error) => {
        hooks.toast(`session failed: ${String(error)}`);
        return null;
      })
      .finally(() => {
        state.creating = false;
        createInFlight = null;
      });
  }
  return await createInFlight;
}

export function attachSessionStream(sessionId: string): void {
  closeSse?.();
  closeSse = null;
  clearStreamingDeltas();
  closeSse = openSseStream(`/api/v1/sessions/${sessionId}/stream`, (event) => {
    applyStreamPayload(sessionId, event);
  });
}

interface CommittedSessionSwitch {
  id: string;
  epoch: number;
  guard?: () => boolean;
}

export async function switchSession(
  id: string,
  options: SwitchSessionOptions = {},
): Promise<void> {
  const taskOptions = queueOptions("session", { guard: options.guard });
  const commit = (context: SelectionContext): CommittedSessionSwitch | null =>
    commitSessionSwitch(id, context, options.guard);
  const committed = (options.selectionSource ?? "user") === "startup"
    ? await selectionQueue.runStartup(taskOptions, commit)
    : await selectionQueue.runUser(taskOptions, commit);
  if (!committed) return;
  await hydrateSession(committed);
}

function commitSessionSwitch(
  id: string,
  context: SelectionContext,
  guard?: () => boolean,
): CommittedSessionSwitch | null {
  if (context.cancelled()) return null;
  // Selecting a session from any page (including Automations/MCP/Settings)
  // immediately returns to the chat surface and keeps nav highlight in sync.
  hooks.showShellView?.("chat");
  const epoch = ++state.selectionEpoch;
  state.session = id;
  persistActiveSession(id);
  clearStreamingDeltas();
  state.events = [];
  state.messages = [];
  state.lastSeq = 0;
  state.verificationStatus = "not_checked";
  state.verificationChecks = [];
  state.diff = [];
  state.diffCall = null;
  state.diffPath = null;
  state.approval = null;
  state.approvalInspect = false;
  state.sessionMcp = null;
  state.workspaceBaseline = null;
  state.sessionSpend = null;
  pendingUserImages = [];
  pendingUserPromptText = "";
  hooks.renderChat();
  return { id, epoch, guard };
}

async function hydrateSession(committed: CommittedSessionSwitch): Promise<void> {
  const { id, epoch, guard } = committed;
  // Hydration runs outside the serialized selection commit so a newer session
  // selection can commit immediately and cancel the stale reads.
  const cancelled = () =>
    Boolean(guard?.()) || state.selectionEpoch !== epoch || state.session !== id;
  if (cancelled()) return;
  await loadEvents(true);
  if (cancelled()) return;
  await loadSessionSummary();
  if (cancelled()) return;
  await syncSelectedRepoToDaemon(id);
  if (cancelled()) return;
  await refreshSessionMcp(id);
  if (cancelled()) return;
  await loadSessionNotes(id);
  if (cancelled()) return;
  await loadSessionVertical(id);
  if (cancelled()) return;
  syncWindowTitle();
  attachSessionStream(id);
  if (deferredBusyRetrySessions.has(id)) {
    const hasQueued = state.queuedPrompts.some((item) => !item.sessionId || item.sessionId === id);
    if (hasQueued) {
      scheduleQueueDrain(id);
    } else {
      deferredBusyRetrySessions.delete(id);
    }
  }
  hooks.renderSidePanel();
  hooks.renderInspector();
}

function queueFollowUp(trimmed: string, sessionId?: string | null): void {
  if (trimmed) {
    enqueuePrompt(trimmed, "follow-up", sessionId ?? undefined);
    hooks.renderChat();
  }
  hooks.toast(t("status.queued"));
}

/** Dequeue the first entry eligible for the target session, preserving per-session FIFO. */
function dequeuePromptForCurrentSession(sessionId: string | null = state.session) {
  const index = state.queuedPrompts.findIndex(
    (item) => !item.sessionId || item.sessionId === sessionId,
  );
  if (index < 0) return null;
  if (index === 0) return dequeuePrompt();
  const [next] = state.queuedPrompts.splice(index, 1);
  state.queuedPrompt = state.queuedPrompts[0]?.text ?? null;
  return next ?? null;
}

function clearQueueDrainForSession(sessionId: string | null): void {
  if (!sessionId) return;
  deferredBusyRetrySessions.delete(sessionId);
  if (queueDrainTimer && queueDrainSession === sessionId) {
    clearTimeout(queueDrainTimer);
    queueDrainTimer = null;
    queueDrainSession = null;
  }
}

/** Retry draining a queue after a daemon busy race settles, bound to its originating session. */
function scheduleQueueDrain(sessionId: string | null, delay = 200): void {
  if (!sessionId) return;
  deferredBusyRetrySessions.add(sessionId);
  if (queueDrainTimer) {
    if (queueDrainSession === sessionId) return;
    clearTimeout(queueDrainTimer);
    queueDrainTimer = null;
  }
  queueDrainSession = sessionId;
  queueDrainTimer = setTimeout(() => {
    queueDrainTimer = null;
    queueDrainSession = null;
    if (state.session !== sessionId) return;
    if (state.pending || submitInFlight || state.creating) {
      scheduleQueueDrain(sessionId, delay);
      return;
    }
    deferredBusyRetrySessions.delete(sessionId);
    const next = dequeuePromptForCurrentSession(sessionId);
    if (next) void sendPrompt(next.text);
  }, delay);
}

interface PromptWorkspaceContext {
  cwd: string;
  envId: string;
  files: string[];
}

function capturePromptWorkspaceContext(): PromptWorkspaceContext {
  return {
    cwd: state.cwd,
    envId: (state.activeEnvironmentId || "local").trim() || "local",
    files: [...state.workspaceFiles],
  };
}

function normalizePromptEnvironmentId(id: string | null | undefined): string {
  return `${id ?? ""}`.trim() || "local";
}

function promptWorkspaceChanged(workspace: PromptWorkspaceContext): boolean {
  return (
    state.cwd !== workspace.cwd ||
    normalizePromptEnvironmentId(state.activeEnvironmentId) !== workspace.envId
  );
}

function sameAttachments(left: Attachment[], right: Attachment[]): boolean {
  if (left.length !== right.length) return false;
  return left.every((item, index) => {
    const other = right[index];
    return (
      Boolean(other) &&
      item.kind === other.kind &&
      item.name === other.name &&
      (item.path ?? "") === (other.path ?? "") &&
      (item.dataBase64 ?? "") === (other.dataBase64 ?? "")
    );
  });
}

/**
 * Put a cancelled prompt back into the composer so the user keeps their text.
 * If the user already typed a newer draft or changed attachments while the
 * call was pending, keep that newer draft and preserve the failed prompt in
 * composer history instead of overwriting the composer.
 */
function restorePromptDraft(
  text: string,
  attachments: Attachment[] = [],
): "restored" | "kept" {
  const prompt = el<HTMLTextAreaElement>("#prompt");
  const currentText = prompt?.value ?? "";
  const attachmentsChanged = !sameAttachments(state.attachments, attachments);
  if (currentText.trim().length > 0 || attachmentsChanged) {
    pushPromptHistory(text);
    hooks.renderChat();
    return "kept";
  }
  if (attachments.length > 0 && state.attachments.length === 0) {
    state.attachments = attachments.map((attachment) => ({ ...attachment }));
  }
  if (prompt) {
    prompt.value = text;
    prompt.focus();
    prompt.dispatchEvent(new Event("input", { bubbles: true }));
  }
  hooks.renderChat();
  return "restored";
}

export async function sendPrompt(text: string): Promise<void> {
  const trimmed = text.trim();
  const hasImages = state.attachments.some((a) => a.kind === "image");
  if (!trimmed && !hasImages) return;
  if (state.pending || submitInFlight) {
    queueFollowUp(trimmed, state.session);
    return;
  }
  if (trimmed.startsWith("/")) {
    await handleSlash(trimmed);
    return;
  }
  if (state.creating) {
    queueFollowUp(trimmed, state.session);
    return;
  }
  // Bind the prompt to the workspace/environment visible at submit time so a
  // queued session or workspace switch cannot redirect mention resolution.
  const workspaceContext = capturePromptWorkspaceContext();
  const draftAttachments = state.attachments.map((attachment) => ({ ...attachment }));
  let targetSession = state.session;
  const createdForPrompt = !targetSession;
  if (!targetSession) {
    try {
      targetSession = await ensureSession(workspaceContext);
    } catch (error) {
      hooks.toast(`session failed: ${String(error)}`);
      const recovery = restorePromptDraft(text, draftAttachments);
      if (recovery === "kept") hooks.toast(t("composer.promptKept"));
      return;
    }
    if (!targetSession) {
      const recovery = restorePromptDraft(text, draftAttachments);
      hooks.toast(t(recovery === "kept" ? "composer.promptKept" : "composer.promptRestored"));
      return;
    }
  }
  clearQueueDrainForSession(targetSession);
  // Capture the target session before any synchronization await so a mid-await
  // session switch cannot redirect this prompt into another conversation.
  const selectionEpoch = state.selectionEpoch;
  submitInFlight = true;
  try {
    await syncSelectedRepoToDaemon(targetSession);
    if (
      !createdForPrompt &&
      (state.session !== targetSession || state.selectionEpoch !== selectionEpoch)
    ) {
      queueFollowUp(trimmed, targetSession);
      return;
    }
    await submitPromptText(trimmed, targetSession, workspaceContext);
  } finally {
    submitInFlight = false;
  }
}

/** Resolve `@path` mentions into a bounded attached-file context block. */
async function buildMentionContext(
  text: string,
  context: PromptWorkspaceContext = capturePromptWorkspaceContext(),
): Promise<string> {
  if (!text.includes("@")) return "";
  const { cwd, envId } = context;
  let files = context.files;
  if (files.length === 0 && cwd) {
    try {
      await apiPost("/api/v1/workspaces/authorize", { cwd, environment_id: envId });
    } catch {
      // Older daemons may not expose explicit authorization.
    }
    try {
      const res = await apiGet<{ files?: string[] }>(
        `/api/v1/files?cwd=${encodeURIComponent(cwd)}&environment_id=${encodeURIComponent(envId)}&limit=5000`,
      );
      if (Array.isArray(res.files)) {
        files = res.files.map(String);
        context.files = files;
        const currentEnv = (state.activeEnvironmentId || "local").trim() || "local";
        if (state.cwd === cwd && currentEnv === envId) {
          state.workspaceFiles = files;
        }
      }
    } catch {
      return "";
    }
  }
  const paths = parseMentionPaths(text, files);
  if (paths.length === 0) return "";
  const blocks: string[] = [];
  let budget = 48 * 1024;
  for (const mentioned of paths.slice(0, 8)) {
    if (budget <= 0) break;
    try {
      const res = await apiGet<{ content?: string; truncated?: boolean }>(
        `/api/v1/files/content?cwd=${encodeURIComponent(cwd)}&environment_id=${encodeURIComponent(envId)}&path=${encodeURIComponent(mentioned)}`,
      );
      const raw = String(res.content ?? "");
      const slice = raw.slice(0, Math.min(budget, 16_000));
      budget -= slice.length;
      blocks.push(`<file path="${mentioned}">\n${slice}\n</file>`);
    } catch {
      blocks.push(`- ${mentioned}`);
    }
  }
  if (blocks.length === 0) return "";
  return `\n\n${t("composer.mentionContextHeader")}\n${blocks.join("\n")}`;
}

/** Deliver a prompt to the active session; never re-routes slash input. */
async function submitPromptText(
  trimmed: string,
  targetSession: string | null = state.session,
  workspaceContext: PromptWorkspaceContext = capturePromptWorkspaceContext(),
): Promise<void> {
  const session = targetSession;
  if (!session) return;
  const imageAttachments = state.attachments.filter(
    (a) => a.kind === "image" && a.dataBase64,
  );
  const images = imageAttachments.map((a) => ({
    name: a.name,
    mime_type: a.mimeType ?? "image/png",
    data_base64: a.dataBase64!,
  }));
  const imageViews: MessageImageView[] = imageAttachments.map((a) => ({
    name: a.name,
    mimeType: a.mimeType ?? "image/png",
    dataBase64: a.dataBase64,
    width: a.width,
    height: a.height,
  }));
  const filePaths = state.attachments
    .filter((a) => a.path && !/^(?:data:|blob:)/i.test(a.path))
    .map((a) => a.path);
  const attachmentContext = filePaths.length
    ? `\n\nAttached files (read them before acting):\n${filePaths.map((path) => `- ${path}`).join("\n")}`
    : "";
  const mentionContext = await buildMentionContext(trimmed, workspaceContext);
  const promptText = `${trimmed}${attachmentContext}${mentionContext}`;
  pendingUserImages = imageViews;
  pendingUserPromptText = promptText;
  state.attachments = [];
  state.pending = true;
  const beforeSeq = state.lastSeq;
  let fallbackError: { message: string; details: string; code: string } | null = null;
  let busyRace = false;
  let completedNormally = false;
  let outcomeStop = "completed";
  stopRequested = false;
  hooks.renderChat();
  try {
    const body: Record<string, unknown> = {
      text: promptText,
      ...promptTurnOptions(state),
    };
    if (images.length > 0) body.images = images;
    const outcome = await apiPost<Json>(`/api/v1/sessions/${session}/prompt`, body);
    outcomeStop = String(outcome.stop ?? "completed");
    completedNormally = outcomeStop === "completed";
    if (outcome.stop && outcome.stop !== "completed" && outcome.stop !== "paused") {
      hooks.toast(t("chat.turnEnded", { stop: String(outcome.stop) }));
    }
  } catch (error) {
    pendingUserImages = [];
    pendingUserPromptText = "";
    const described = describeError(error);
    const status = Number((error as { status?: unknown } | null)?.status ?? 0);
    const isStructuredBusy =
      /^session_?busy$/i.test(described.code) ||
      /\b(?:daemon\s+http\s+409|sessionbusy|session_busy)\b/i.test(described.message);
    busyRace =
      (status === 409 &&
        (isStructuredBusy || /active turn|session is busy/i.test(described.message))) ||
      (status === 0 && isStructuredBusy);
    if (busyRace) {
      // The client queue normally prevents this; a rare daemon race must keep
      // the user's text by enqueueing it bound to its originating session.
      queueFollowUp(trimmed, session);
    } else {
      fallbackError = described;
      outcomeStop = "error";
    }
  } finally {
    state.pending = false;
    try {
      await loadEvents();
      await loadSessionSummary();
    } catch (error) {
      hooks.toast(`refresh failed: ${describeError(error).message}`);
    }
    if (state.session === session && fallbackError) {
      const journalLoggedError = state.events.some(
        (event) => Number(event.seq ?? 0) > beforeSeq && event.kind?.type === "error",
      );
      if (!journalLoggedError) {
        clearProvisionalStreaming(true);
        state.messages.push({
          role: "error",
          text: localizeSpendCapError(fallbackError.message) ?? fallbackError.message,
          tools: [],
          errorCode: fallbackError.code,
          details: fallbackError.details,
        });
      }
    }
    hooks.renderChat();
    hooks.renderInspector();
    void loadVerticalPanels("turn_end");
    submitInFlight = false;
    const explicitSteer = pendingSteerDispatch;
    if (busyRace) {
      const stopped = stopRequested && !explicitSteer;
      stopRequested = false;
      pendingSteerDispatch = false;
      if (!stopped) scheduleQueueDrain(session);
      return;
    }
    const eventsDuringTurn = state.events.filter(
      (event) => Number(event.seq ?? 0) > beforeSeq,
    );
    const journalCancelled = eventsDuringTurn.some(
      (event) => event.kind?.type === "turn_cancelled",
    );
    const journalError = eventsDuringTurn.some((event) => event.kind?.type === "error");
    const stopped = stopRequested && !explicitSteer;
    stopRequested = false;
    pendingSteerDispatch = false;
    // Only a clean normal completion may auto-drain the queue. Stop, cancel,
    // paused turns, and fatal backend errors leave queued prompts paused until
    // the user explicitly sends them.
    const cleanCompletion =
      completedNormally && !fallbackError && !stopped && !journalCancelled && !journalError;
    if (!cleanCompletion) {
      if (
        explicitSteer &&
        !fallbackError &&
        !journalError &&
        !stopped &&
        state.session === session &&
        state.queuedPrompts[0]?.kind === "steer" &&
        (!state.queuedPrompts[0].sessionId || state.queuedPrompts[0].sessionId === session)
      ) {
        const steer = dequeuePromptForCurrentSession(session);
        if (steer) void sendPrompt(steer.text);
      }
      return;
    }
    if (state.session !== session) return;
    const next = dequeuePromptForCurrentSession(session);
    if (next) void sendPrompt(next.text);
  }
}

/** Resume a paused turn (or continue the current task) with a fresh budget. */
export async function continueTurn(): Promise<void> {
  await sendPrompt(t("chat.continuePrompt"));
}

/** Resend the most recent user prompt after a failure. */
export async function retryLastPrompt(): Promise<void> {
  const lastUser = [...state.messages].reverse().find((message) => message.role === "user");
  if (!lastUser || !lastUser.text.trim()) {
    hooks.toast(t("chat.noRetryPrompt"));
    return;
  }
  await sendPrompt(lastUser.text);
}

const sendingQueuedIds = new Set<string>();

/**
 * Send a queued prompt immediately: move it to the front as a steer prompt,
 * cancel the running turn when active, and drain it as soon as the turn is
 * idle. When idle, submit immediately.
 */
export async function sendQueuedNow(id: string): Promise<void> {
  if (sendingQueuedIds.has(id)) return;
  const found = state.queuedPrompts.find((item) => item.id === id);
  if (!found) return;
  if (found.sessionId && found.sessionId !== state.session) return;
  // Already promoted to a steer with an active dispatch intent while the turn
  // is cancelling; avoid a second cancel/send from a double-click, while still
  // allowing an explicit Send now after Stop cleared pendingSteerDispatch.
  if (
    state.pending &&
    pendingSteerDispatch &&
    found.kind === "steer" &&
    state.queuedPrompts[0]?.id === id
  ) {
    return;
  }
  sendingQueuedIds.add(id);
  try {
    const steer = { ...found, kind: "steer" as const };
    state.queuedPrompts = [
      steer,
      ...state.queuedPrompts.filter((item) => item.id !== id),
    ];
    state.queuedPrompt = state.queuedPrompts[0]?.text ?? null;
    hooks.renderChat();
    clearQueueDrainForSession(state.session);
    if (state.pending) {
      pendingSteerDispatch = true;
      await requestTurnCancel();
      // The in-flight turn's finally dispatches this explicitly promoted steer
      // once its own cancellation settles; ordinary queued prompts stay paused.
      return;
    }
    const next = dequeuePromptForCurrentSession();
    if (next) await sendPrompt(next.text);
  } finally {
    sendingQueuedIds.delete(id);
  }
}

/** Load a queued prompt back into the composer and remove it from the queue. */
export function editQueuedPrompt(id: string): void {
  const found = state.queuedPrompts.find((item) => item.id === id);
  if (!found) return;
  removeQueuedPrompt(id);
  const prompt = el<HTMLTextAreaElement>("#prompt");
  if (prompt) {
    prompt.value = found.text;
    prompt.focus();
    prompt.dispatchEvent(new Event("input", { bubbles: true }));
  }
  hooks.renderChat();
}

/** Rename a session by id (or the active session when omitted). */
export async function renameSession(title: string, sessionId?: string): Promise<boolean> {
  const target = (sessionId ?? state.session ?? "").trim();
  const trimmed = title.trim();
  if (!target) {
    hooks.toast(t("session.renameNoSession"));
    return false;
  }
  if (!trimmed) {
    hooks.toast(t("session.renameEmpty"));
    return false;
  }
  try {
    const res = await apiPost<Json>(`/api/v1/sessions/${encodeURIComponent(target)}/rename`, {
      title: trimmed,
    });
    const finalTitle = String(res.session?.title ?? res.title ?? trimmed);
    state.sessions = state.sessions.map((row) =>
      row.id === target ? { ...row, title: finalTitle } : row,
    );
    if (state.session === target) {
      state.title = finalTitle;
      syncWindowTitle();
      hooks.renderChat();
    }
    hooks.renderSidePanel();
    hooks.toast(t("session.renamed"));
    return true;
  } catch (error) {
    hooks.toast(t("session.renameFailedError", { error: String(error) }));
    return false;
  }
}

/** Duplicate / fork a session from its journal and switch to the copy. */
export async function forkSession(sessionId?: string, title?: string): Promise<void> {
  const target = (sessionId ?? state.session ?? "").trim();
  if (!target) {
    hooks.toast(t("session.renameNoSession"));
    return;
  }
  try {
    const res = await apiPost<Json>(
      `/api/v1/sessions/${encodeURIComponent(target)}/branch`,
      { title: title ?? null },
    );
    const createdId = String(res.session?.id ?? res.id ?? "").trim();
    await refreshCatalog();
    if (createdId) await switchSession(createdId);
    hooks.toast(t("session.forked"));
  } catch (error) {
    hooks.toast(t("session.forkFailed", { error: String(error) }));
  }
}

/** Delete a session journal without touching workspace files on disk. */
export async function deleteSession(sessionId?: string): Promise<boolean> {
  const target = (sessionId ?? state.session ?? "").trim();
  if (!target) return false;
  try {
    await apiDelete(`/api/v1/sessions/${encodeURIComponent(target)}`);
    state.sessions = state.sessions.filter((row) => row.id !== target);
    if (state.session === target) newDraft();
    hooks.renderChat();
    hooks.renderSidePanel();
    hooks.toast(t("session.deleted"));
    return true;
  } catch (error) {
    hooks.toast(t("session.deleteFailed", { error: String(error) }));
    return false;
  }
}

/** Export one session journal as a Markdown download. */
export async function exportSessionTranscript(sessionId?: string): Promise<void> {
  const target = (sessionId ?? state.session ?? "").trim();
  if (!target) return;
  try {
    const [snapshot, page, notesRes] = await Promise.all([
      apiGet<Json>(`/api/v1/sessions/${encodeURIComponent(target)}`),
      apiGet<{ events?: Json[] }>(
        `/api/v1/sessions/${encodeURIComponent(target)}/events?after_seq=0&limit=1000`,
      ),
      apiGet<{ notes?: Json[] }>(`/api/v1/sessions/${encodeURIComponent(target)}/notes`).catch(() => ({ notes: [] })),
    ]);
    const summary = (snapshot.summary ?? snapshot.session?.summary ?? snapshot.session ?? {}) as Json;
    const environment = state.activeEnvironmentId && state.activeEnvironmentId !== "local"
      ? state.activeEnvironmentId
      : t("env.local");
    const transcript = buildTranscriptMarkdown(
      {
        title: String(summary.title ?? (target === state.session ? state.title : "")),
        sessionId: target,
        cwd: String(summary.cwd ?? state.cwd ?? ""),
        environment,
        branch: String(summary.branch ?? state.branch ?? ""),
        model: String(summary.model ?? state.model ?? ""),
      },
      page.events ?? [],
      Array.isArray(notesRes.notes) ? notesRes.notes : [],
    );
    if (typeof document === "undefined" || typeof URL === "undefined" || typeof Blob === "undefined") {
      throw new Error("download unavailable");
    }
    const blob = new Blob([transcript], { type: "text/markdown;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = `fcode-session-${target.slice(0, 8)}.md`;
    anchor.style.display = "none";
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1_500);
    hooks.toast(t("session.exported"));
  } catch (error) {
    hooks.toast(t("session.exportFailed", { error: String(error) }));
  }
}

export async function handleSlash(line: string): Promise<void> {
  const [command, ...rest] = line.trim().split(/\s+/);
  const arg = rest.join(" ").trim();
  if (command === "/help") {
    hooks.showHelp();
    return;
  }
  if (command === "/clear") {
    state.messages = [];
    state.diff = [];
    hooks.renderChat();
    hooks.toast("local transcript cleared");
    return;
  }
  if (command === "/automations") {
    hooks.openAutomationsStudio();
    return;
  }
  if (command === "/note") {
    if (!arg) {
      hooks.toast(t("notes.usage"));
      return;
    }
    if (!state.session) await ensureSession();
    if (!state.session) return;
    const [title, body] = arg.includes("::")
      ? arg.split("::", 2).map((part) => part.trim())
      : [arg.trim(), ""];
    await addSessionNote(title ?? arg, body ?? "");
    await loadSessionNotes();
    hooks.renderInspector();
    return;
  }
  if (command === "/notes") {
    state.inspector = "notes";
    await loadSessionNotes();
    hooks.renderInspector();
    hooks.setInspector?.(true);
    return;
  }
  if (command === "/panels") {
    if (!state.activeVertical) {
      hooks.toast(t("vertical.noActive"));
      return;
    }
    state.inspector = "vertical";
    await Promise.all([
      loadVerticalPanels(),
      loadVerticalStatusPills(),
      loadVerticalSettings(),
    ]);
    hooks.renderInspector();
    hooks.setInspector?.(true);
    return;
  }
  if (command === "/vertical") {
    if (!arg) {
      state.inspector = "vertical";
      await loadVerticals();
      hooks.renderInspector();
      hooks.setInspector?.(true);
      return;
    }
    if (!state.session) await ensureSession();
    if (!state.session) return;
    if (["clear", "off", "none"].includes(arg.toLowerCase())) {
      await activateVertical({ clear: true });
    } else if (arg.startsWith("/")) {
      await activateVertical({ slash_command: arg });
    } else if (arg.includes(" ")) {
      const [vertical, mode] = arg.split(/\s+/, 2);
      await activateVertical({ vertical, mode });
    } else {
      await activateVertical({ vertical: arg });
    }
    return;
  }


  if (command === "/providers") {
    hooks.openProviderWizard();
    return;
  }
  if (command === "/ask" || command === "/plan" || command === "/auto") {
    const mapped: Record<string, PermissionMode> = {
      "/ask": "ask",
      "/plan": "plan",
      "/auto": "auto-edit",
    };
    state.permissionMode = mapped[command];
    localStorage.setItem("fcode-permission", state.permissionMode);
    if (state.session) {
      try {
        await apiPost(`/api/v1/sessions/${state.session}/permission`, { mode: state.permissionMode });
      } catch (error) {
        hooks.toast(String(error));
      }
    }
    hooks.renderChat();
    hooks.toast(`permission · ${state.permissionMode}`);
    return;
  }
  if (command === "/model") {
    if (arg) await switchModel(arg);
    else el<HTMLButtonElement>("#model-button")?.click();
    return;
  }
  if (command === "/swarm") {
    if (arg) await startSwarm(arg);
    else hooks.showSwarmModal();
    return;
  }
  if (command === "/rename") {
    if (!arg) {
      if (hooks.openRenameSession) hooks.openRenameSession();
      else hooks.toast(t("session.renameUsage"));
    } else {
      await renameSession(arg);
    }
    return;
  }
  if (command === "/undo") {
    await revertEdit();
    return;
  }
  if (await handleWorkspaceSlash(command, arg)) return;
  if (await handleSettingsSlash(command, arg)) return;
  // Vertical mode slash commands (/math, /prove, /hack, /bounty, ...).
  const verticalMode = (state.verticalPacks as any[])
    .flatMap((pack) => (Array.isArray(pack?.modes) ? pack.modes.map((mode: any) => ({ pack, mode })) : []))
    .find(({ mode }) => String(mode?.slash_command ?? "").toLowerCase() === command.toLowerCase());
  if (verticalMode) {
    if (!state.session) await ensureSession();
    if (!state.session) return;
    await activateVertical({
      vertical: verticalMode.pack.id,
      mode: verticalMode.mode.id,
    });
    return;
  }
  // Plugin/bundle slash commands registered in the daemon runtime.
  const pluginCommands = new Set(
    (Array.isArray((state as any).pluginsRuntime?.commands) ? (state as any).pluginsRuntime.commands : [])
      .map((raw: any) => {
        const name = String(raw?.name ?? "").trim();
        return name ? (name.startsWith("/") ? name : `/${name}`).toLowerCase() : "";
      })
      .filter(Boolean),
  );
  const builtinSlash = new Set([
    "/rename", "/undo", "/clear", "/help", "/model", "/swarm", "/ask", "/plan", "/auto",
    "/providers", "/automations", "/memory", "/note", "/notes", "/panels", "/vertical",
  ]);
  if (command && !builtinSlash.has(command.toLowerCase()) && pluginCommands.has(command.toLowerCase())) {
    try {
      const res = await apiPost<Json>("/api/v1/commands/run", {
        command,
        args: arg ? arg.split(/\s+/) : [],
        cwd: state.cwd,
      });
      const output = String(res.output ?? "").trim();
      pushSystemNote(`${String(res.command ?? command)} · ${String(res.plugin ?? "plugin")}${output ? `\n${output}` : ""}`);
      hooks.toast(`${String(res.command ?? command)} ok`);
      hooks.renderChat();
      return;
    } catch (error) {
      hooks.toast(String(error));
      return;
    }
  }
  // Unknown slash lines are delivered to the agent as ordinary prompt text.
  if (!state.session) await ensureSession();
  if (!state.session) return;
  await submitPromptText(line.trim());
}

export async function switchModel(model: string): Promise<void> {
  const base = model.split("#")[0].trim();
  if (!base) return;
  if (!state.session) {
    setBaseModel(base);
    void patchSettings({ default_model: modelWithEffort(base, state.reasoning) });
    hooks.renderChat();
    return;
  }
  const session = state.session;
  try {
    await apiPost(`/api/v1/sessions/${session}/model`, {
      model: modelWithEffort(base, state.reasoning),
    });
    if (state.session === session) {
      setBaseModel(base);
      void patchSettings({ default_model: modelWithEffort(base, state.reasoning) });
      hooks.toast(`model · ${base} · ${state.reasoning}`);
      hooks.renderChat();
      await loadEvents();
    }
  } catch (error) {
    hooks.toast(`model switch failed: ${String(error)}`);
  }
}

export async function resolveApproval(decision: ApprovalDecision): Promise<void> {
  const approval = state.approval;
  if (!approval || approval.state !== "pending") return;
  if (!state.session) {
    hooks.toast("no active session for approval");
    return;
  }
  const approvalId = String(approval.approval_id ?? "");
  const humanDecision =
    decision === "deny"
      ? "denied"
      : decision === "approve_for_session"
        ? "approved for session"
        : "allowed once";
  state.approval = {
    ...approval,
    state:
      decision === "deny"
        ? "denied"
        : decision === "approve_for_session"
          ? "approved_for_session"
          : "approved",
  };
  state.approvalInspect = false;
  hooks.renderChat();
  try {
    await apiPost(`/api/v1/sessions/${state.session}/approvals`, {
      approval_id: approvalId,
      decision,
    });
    // The banner must never linger above the composer once the daemon
    // accepted the decision; leave a quiet note in the timeline instead.
    state.approval = null;
    state.approvalInspect = false;
    if (state.sessionStatus === "awaiting_approval") {
      state.sessionStatus = state.pending ? "active" : "idle";
    }
    pushSystemNote(`approval ${humanDecision}`);
    hooks.toast(`approval sent · ${humanDecision}`);
    hooks.renderChat();
    await loadEvents();
  } catch (error) {
    state.approval = { ...approval, state: "pending" };
    hooks.toast(`approval failed: ${String(error)}`);
    hooks.renderChat();
  }
}

export async function revertEdit(): Promise<void> {
  if (!state.session || !state.diffCall) {
    hooks.toast("no checkpointed edit to undo");
    return;
  }
  try {
    await apiPost(`/api/v1/sessions/${state.session}/undo`, { call_id: state.diffCall });
    state.diff = [];
    state.diffCall = null;
    await loadEvents();
    hooks.renderInspector();
    hooks.toast("checkpoint restored");
  } catch (error) {
    hooks.toast(`undo failed: ${String(error)}`);
  }
}

export async function startSwarm(goal: string): Promise<void> {
  try {
    const res = await apiPost<Json>("/api/v1/swarms", {
      goal,
      cwd: state.cwd,
      model: modelWithEffort(state.model, state.reasoning),
      auto_route: state.orchestratorMode === "auto",
      role_overrides: state.swarmRoleOverrides,
    });
    state.swarm = res;
    state.inspector = "swarm";
    await loadSwarm();
    hooks.toast("Swarm launched");
  } catch (error) {
    hooks.toast(`Swarm failed: ${String(error)}`);
  }
}

async function requestTurnCancel(): Promise<void> {
  if (!state.session) return;
  // Capture the selection before awaiting: if the user switches sessions while
  // the cancel is in flight, clearing and rendering would wipe the newly
  // selected session's provisional stream instead of the one being stopped.
  const session = state.session;
  const epoch = state.selectionEpoch;
  // The turn this cancel is about. A steer can start a newer turn before the
  // cancel response arrives, so cleanup may only touch this turn's state.
  const requestedTurn = provisionalStreamingTurn() ?? streamingBufferTurn();
  try {
    const res = await apiPost<Json>(`/api/v1/sessions/${session}/cancel`, {});
    if (state.session === session && state.selectionEpoch === epoch) {
      const affectedTurn = String(res?.turnId ?? requestedTurn ?? "");
      if (affectedTurn) finalizeStreamTurn(affectedTurn);
      const liveTurn = provisionalStreamingTurn() ?? streamingBufferTurn();
      if (!liveTurn || liveTurn === affectedTurn) clearProvisionalStreaming(true);
      hooks.renderChat();
    }
    hooks.toast("stop requested");
  } catch (error) {
    hooks.toast(`stop failed: ${String(error)}`);
  }
}

export async function stopTurn(): Promise<void> {
  if (!state.session) return;
  // Explicit Stop pauses automatic queue draining for the in-flight turn and
  // overrides any pending Send-now steer or drain timer.
  stopRequested = true;
  pendingSteerDispatch = false;
  clearQueueDrainForSession(state.session);
  await requestTurnCancel();
}
