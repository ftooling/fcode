// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Pure background-activity tracking and hidden-poll scheduling for tray notifications.

export type TrayNoticeKind = "approval_required" | "turn_finished";

export interface TrayBackgroundNotice {
  kind: TrayNoticeKind;
  sessionId: string | null;
  title: string | null;
}

export interface TrayActivityInput {
  hidden: boolean;
  active: boolean;
  approvalPending: boolean;
  approvalId: string;
  sessionId: string;
  title: string;
}

export interface TrayActivityDecision {
  refresh: boolean;
  notice: TrayBackgroundNotice | null;
}

export class TrayActivityTracker {
  private backgroundWasActive = false;
  private lastNoticeSession: string | null = null;
  private lastApprovalNotice = "";
  private lastFinishedNotice = "";
  private lastTrayActivityKey = "";

  observe(input: TrayActivityInput): TrayActivityDecision {
    const { hidden, active, approvalPending, approvalId, sessionId, title } = input;
    if (sessionId !== this.lastNoticeSession) {
      this.lastNoticeSession = sessionId;
      this.backgroundWasActive = false;
      this.lastApprovalNotice = "";
      this.lastFinishedNotice = "";
    }
    if (!hidden) {
      this.backgroundWasActive = active;
      this.lastApprovalNotice = "";
      this.lastFinishedNotice = "";
    }
    const activityKey = `${active ? "active" : "idle"}:${approvalPending ? approvalId : ""}`;
    let refresh = false;
    if (activityKey !== this.lastTrayActivityKey) {
      this.lastTrayActivityKey = activityKey;
      refresh = true;
    }
    let notice: TrayBackgroundNotice | null = null;
    if (hidden) {
      if (approvalPending) {
        if (approvalId !== this.lastApprovalNotice) {
          this.lastApprovalNotice = approvalId;
          notice = {
            kind: "approval_required",
            sessionId: sessionId || null,
            title: title || null,
          };
        }
      } else if (this.backgroundWasActive && !active) {
        const noticeKey = `finished:${sessionId}:${title}`;
        if (noticeKey !== this.lastFinishedNotice) {
          this.lastFinishedNotice = noticeKey;
          notice = {
            kind: "turn_finished",
            sessionId: sessionId || null,
            title: title || null,
          };
        }
      }
    }
    if (active) {
      this.lastFinishedNotice = "";
    }
    this.backgroundWasActive = active;
    return { refresh, notice };
  }
}

export interface SessionPollTickInput {
  hidden: boolean;
  pending: boolean;
  approvalPending: boolean;
  observe: () => void;
  poll: () => void;
}

/** Always observe transitions before skipping hidden idle API polling. */
export function runSessionPollTick(input: SessionPollTickInput): void {
  input.observe();
  if (input.hidden && !input.pending && !input.approvalPending) return;
  input.poll();
}
