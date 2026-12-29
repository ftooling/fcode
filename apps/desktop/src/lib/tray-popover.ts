// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Pure helpers for the tray quick-popover session list, approval replay and layout.

export type PopoverSessionStatus = "running" | "awaiting" | "idle";

export interface PopoverSession {
  id: string;
  title: string;
  status: PopoverSessionStatus;
}

export interface PendingApproval {
  approvalId: string;
  summary: string;
}

export interface TrayEvent {
  seq?: number;
  kind?: {
    type?: string;
    data?: Record<string, unknown>;
  };
}

export const POPOVER_BODY_STYLE =
  "margin:0;background:#111113;color:#f4f4f5;overflow-y:auto;overflow-x:hidden;";
export const POPOVER_RECENT_EVENT_LIMIT = 200;
const POPOVER_SESSION_LIMIT = 5;

const STATUS_PRIORITY: Record<PopoverSessionStatus, number> = {
  awaiting: 0,
  running: 1,
  idle: 2,
};

export function popoverStatus(raw: unknown): PopoverSessionStatus {
  const text = String(raw ?? "").trim().toLowerCase();
  if (text === "running" || text === "active") return "running";
  if (text === "awaiting_approval") return "awaiting";
  return "idle";
}

/** Map daemon session rows and prioritize awaiting/running before truncating. */
export function buildPopoverSessions(
  entries: Array<Record<string, unknown>>,
  limit = POPOVER_SESSION_LIMIT,
): PopoverSession[] {
  return entries
    .map((entry, index) => {
      const id = String(entry.id ?? "").trim();
      const rawTitle = String(entry.title ?? "").trim();
      return {
        index,
        session: {
          id,
          title: rawTitle || id,
          status: popoverStatus(entry.status),
        },
      };
    })
    .filter(({ session }) => session.id.length > 0)
    .sort(
      (left, right) =>
        STATUS_PRIORITY[left.session.status] - STATUS_PRIORITY[right.session.status]
        || left.index - right.index,
    )
    .slice(0, limit)
    .map(({ session }) => session);
}

/** Disable every approval control so a second decision cannot be sent
 * when the refresh after a successful decision fails. */
export function markApprovalDecided(container: HTMLElement): void {
  for (const button of container.querySelectorAll("button")) {
    button.disabled = true;
  }
}

/** Drop a replayed pending approval that this popover already decided. */
export function filterResolvedApproval(
  pending: PendingApproval | null,
  resolvedIds: ReadonlySet<string>,
): PendingApproval | null {
  if (pending && resolvedIds.has(pending.approvalId)) return null;
  return pending;
}

function applyApprovalEvent(
  pending: PendingApproval | null,
  event: TrayEvent,
  fallbackSummary: string,
): PendingApproval | null {
  const type = event.kind?.type;
  const data = event.kind?.data ?? {};
  if (type === "approval_requested") {
    const approvalId = String(data.approval_id ?? "");
    if (approvalId) {
      return {
        approvalId,
        summary: String(data.summary ?? fallbackSummary),
      };
    }
    return pending;
  }
  if (type === "approval_resolved") {
    const resolvedId = String(data.approval_id ?? "");
    if (!pending || !resolvedId || pending.approvalId === resolvedId) {
      return null;
    }
  }
  return pending;
}

export interface TraySessionSummary {
  last_seq?: number;
}

/** Snapshot envelope as served by the daemon and tolerated by the desktop store. */
export interface TraySnapshot {
  summary?: TraySessionSummary | null;
  session?: (TraySessionSummary & { summary?: TraySessionSummary | null }) | null;
  events?: TrayEvent[];
}

/**
 * Replay approval events from the latest bounded event window so a pending
 * request near the tail is found or cleared without walking the whole journal.
 */
export async function loadPendingApproval(options: {
  snapshot?: TraySnapshot | null;
  initialEvents?: TrayEvent[];
  events?: TrayEvent[];
  fetchRecent?: (limit: number) => Promise<TrayEvent[]>;
  fallbackSummary: string;
}): Promise<PendingApproval | null> {
  const { snapshot = null, fetchRecent, fallbackSummary } = options;
  let pending: PendingApproval | null = null;
  const apply = (events: TrayEvent[]) => {
    for (const event of events) {
      pending = applyApprovalEvent(pending, event, fallbackSummary);
    }
  };
  const initialEvents =
    options.events
    ?? options.initialEvents
    ?? (Array.isArray(snapshot?.events) ? snapshot.events : []);
  apply(initialEvents);
  if (fetchRecent) {
    apply(await fetchRecent(POPOVER_RECENT_EVENT_LIMIT));
  }
  return pending;
}
