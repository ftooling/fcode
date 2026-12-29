// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Pending tray session selection, retried until the daemon can open it.

export interface TraySessionCoordinatorDeps {
  isDaemonOnline: () => boolean;
  currentSession: () => string | null;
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
  let requested = false;
  let revision = 0;
  let draining: Promise<boolean> | null = null;

  const run = async (): Promise<boolean> => {
    let applied = false;
    while (pending && deps.isDaemonOnline()) {
      const id = pending;
      const rev = revision;
      try {
        await deps.switchSession(id);
      } catch {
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
      requested = true;
      revision += 1;
      return drain();
    },
    drain,
    hasPending: () => pending !== null,
    hasRequest: () => requested,
  };
}
