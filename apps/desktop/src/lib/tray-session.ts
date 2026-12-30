// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Pending tray session selection, retried until the daemon can open it.

export interface TraySessionCoordinatorDeps {
  isDaemonOnline: () => boolean;
  isWorkspaceRestored: () => boolean;
  currentSession: () => string | null;
  selectionEpoch: () => number;
  switchSession: (sessionId: string) => Promise<void>;
  ack: (sessionId: string) => Promise<void>;
}

export interface TraySessionCoordinator {
  /** Queue a tray session pick and attempt to apply it immediately. */
  request(sessionId: string): Promise<boolean>;
  /** Retry the queued pick when the daemon is or becomes available. */
  drain(): Promise<boolean>;
  /** Whether a pick is still waiting for the daemon or a retry. */
  hasPending(): boolean;
  /** Whether any tray pick arrived during this window's lifetime. */
  hasRequest(): boolean;
}

export function createTraySessionCoordinator(
  deps: TraySessionCoordinatorDeps,
): TraySessionCoordinator {
  let pending: string | null = null;
  let pendingEpoch = 0;
  let workspaceReady = false;
  let requested = false;
  let revision = 0;
  let draining: Promise<boolean> | null = null;

  const run = async (): Promise<boolean> => {
    let applied = false;
    if (!deps.isWorkspaceRestored()) return applied;
    if (!workspaceReady) {
      // Startup workspace restoration may itself select a draft or session;
      // it must not look like newer user navigation for a tray pick that was
      // queued before restoration finished.
      workspaceReady = true;
      pendingEpoch = deps.selectionEpoch();
    }
    while (pending && deps.isDaemonOnline()) {
      if (deps.selectionEpoch() !== pendingEpoch) {
        // A newer explicit selection superseded this tray request.
        pending = null;
        return applied;
      }
      const id = pending;
      const rev = revision;
      const epochBefore = deps.selectionEpoch();
      const sessionBefore = deps.currentSession();
      try {
        await deps.switchSession(id);
      } catch {
        if (rev !== revision) return applied;
        const epochAfter = deps.selectionEpoch();
        const sessionAfter = deps.currentSession();
        if (
          epochAfter > epochBefore + 1 ||
          (sessionAfter !== sessionBefore && sessionAfter !== id)
        ) {
          // A newer explicit selection happened while this attempt failed.
          pending = null;
          return applied;
        }
        // Remember our own attempt's epoch so only later navigation discards
        // the retained request.
        pendingEpoch = epochAfter;
        return applied;
      }
      if (rev !== revision) continue;
      if (deps.currentSession() !== id) {
        // A newer explicit selection superseded this tray request.
        pending = null;
        return applied;
      }
      pending = null;
      try {
        await deps.ack(id);
      } catch {
        // Acknowledgement is best-effort; the backend pending was already used.
      }
      applied = true;
    }
    return applied;
  };

  const drain = (): Promise<boolean> => {
    if (!draining) {
      draining = run().finally(() => {
        draining = null;
      });
    }
    return draining;
  };

  return {
    request(sessionId: string): Promise<boolean> {
      const id = String(sessionId ?? "").trim();
      if (!id) return Promise.resolve(false);
      pending = id;
      pendingEpoch = deps.selectionEpoch();
      requested = true;
      revision += 1;
      return drain();
    },
    drain,
    hasPending: () => pending !== null,
    hasRequest: () => requested,
  };
}
