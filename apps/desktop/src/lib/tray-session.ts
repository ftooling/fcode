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
  /** Surface a request that failed permanently instead of retrying it. */
  reportError?: (error: unknown) => void;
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

function errorStatus(error: unknown): number {
  const candidates: unknown[] = [];
  if (typeof error === "string") {
    candidates.push(error);
  } else if (error && typeof error === "object") {
    const value = error as { status?: unknown; message?: unknown; details?: unknown };
    const status = Number(value.status);
    if (Number.isInteger(status) && status > 0) return status;
    candidates.push(value.message, value.details);
  }
  for (const candidate of candidates) {
    if (typeof candidate !== "string") continue;
    const match = /\b(?:daemon\s+)?HTTP\s+(\d{3})\b/i.exec(candidate);
    if (match) return Number(match[1]);
  }
  return 0;
}

/** Whether a session-open failure is permanent (deleted or invalid session). */
export function isPermanentSessionError(error: unknown): boolean {
  let retryable: unknown;
  let code = "";
  if (error && typeof error === "object") {
    const value = error as { retryable?: unknown; code?: unknown };
    retryable = value.retryable;
    code = String(value.code ?? "").toLowerCase().replace(/[^a-z0-9]/g, "");
  }
  if (retryable === true) return false;
  if (code === "sessionnotfound" || code === "invalidsessionid" || code === "notfound") return true;
  const status = errorStatus(error);
  if (status < 400 || status >= 500) return false;
  return status !== 408 && status !== 429;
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
  let drainRequested = false;
  let attempting: string | null = null;

  const ackBestEffort = async (id: string): Promise<void> => {
    try {
      await deps.ack(id);
    } catch {
      // Acknowledgement is best-effort; the backend pending was already used.
    }
  };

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
        const discarded = pending;
        pending = null;
        await ackBestEffort(discarded);
        return applied;
      }
      const id = pending;
      const rev = revision;
      const epochBefore = deps.selectionEpoch();
      const sessionBefore = deps.currentSession();
      attempting = id;
      try {
        await deps.switchSession(id);
      } catch (error) {
        if (rev !== revision) {
          // A newer tray request replaced this one while it failed. Clear only
          // the superseded native entry, then process the newer pick.
          if (pending !== id) await ackBestEffort(id);
          if (!pending) return applied;
          continue;
        }
        const epochAfter = deps.selectionEpoch();
        const sessionAfter = deps.currentSession();
        const superseded =
          epochAfter > epochBefore + 1 ||
          (sessionAfter !== sessionBefore && sessionAfter !== id);
        const permanent = isPermanentSessionError(error);
        if (superseded || permanent) {
          pending = null;
          await ackBestEffort(id);
          if (permanent && !superseded) deps.reportError?.(error);
          return applied;
        }
        // Remember our own attempt's epoch so only later navigation discards
        // the retained request.
        pendingEpoch = epochAfter;
        return applied;
      } finally {
        attempting = null;
      }
      if (rev !== revision) {
        // A newer tray request superseded this attempted pick.
        if (pending !== id) await ackBestEffort(id);
        if (!pending) return applied;
        continue;
      }
      if (deps.currentSession() !== id) {
        // A newer explicit selection superseded this tray request.
        pending = null;
        await ackBestEffort(id);
        return applied;
      }
      pending = null;
      await ackBestEffort(id);
      applied = true;
    }
    return applied;
  };

  const drain = (): Promise<boolean> => {
    if (draining) {
      drainRequested = true;
      return draining;
    }
    const cycle = async (): Promise<boolean> => {
      let applied = false;
      do {
        drainRequested = false;
        if (await run()) applied = true;
      } while (drainRequested);
      return applied;
    };
    draining = cycle().finally(() => {
      draining = null;
      if (drainRequested) {
        drainRequested = false;
        void drain().catch(() => {});
      }
    });
    return draining;
  };

  return {
    request(sessionId: string): Promise<boolean> {
      const id = String(sessionId ?? "").trim();
      if (!id) return Promise.resolve(false);
      const discarded = pending;
      pending = id;
      pendingEpoch = deps.selectionEpoch();
      requested = true;
      revision += 1;
      if (discarded && discarded !== id && discarded !== attempting) {
        void ackBestEffort(discarded);
      }
      return drain();
    },
    drain,
    hasPending: () => pending !== null,
    hasRequest: () => requested,
  };
}
