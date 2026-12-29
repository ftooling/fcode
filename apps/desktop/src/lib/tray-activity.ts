// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Hidden poll scheduling for the desktop renderer.

export interface SessionPollTickInput {
  hidden: boolean;
  pending: boolean;
  approvalPending: boolean;
  poll: () => void;
}

/** Skip hidden idle polling while keeping active or pending sessions fresh. */
export function runSessionPollTick(input: SessionPollTickInput): void {
  if (input.hidden && !input.pending && !input.approvalPending) return;
  input.poll();
}
