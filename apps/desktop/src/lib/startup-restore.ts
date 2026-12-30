// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Startup workspace restoration gate. Blocks tray session picks until startup
//! restoration settles, retries after the daemon comes back, and releases the
//! block on a final failure so a usable window never locks the tray out.

export interface StartupRestoreDeps {
  /** Fail while the daemon is unreachable; resolve when it is healthy. */
  checkDaemon: () => Promise<void>;
  /** Restore workspace state and apply the routed startup workspace. */
  restore: () => Promise<void>;
  /** Called when an attempt cannot reach the daemon; `final` releases the block. */
  onOffline: (error: unknown, final: boolean) => void;
  /** Called when the daemon is reachable but restoration itself fails. */
  onFailure: (error: unknown) => void;
  /** Called once restoration succeeds and the block has been released. */
  onReady: () => Promise<void> | void;
}

export interface StartupRestoreGate {
  /** Whether tray session picks are no longer blocked by startup restoration. */
  isRestored: () => boolean;
  /** Run restoration now, or retry it after an offline start. */
  run: () => Promise<boolean>;
}

export function createStartupRestoreGate(
  deps: StartupRestoreDeps,
): StartupRestoreGate {
  let restored = false;
  let settled = false;
  let attempts = 0;
  let running: Promise<boolean> | null = null;
  let rerun = false;

  const attempt = async (): Promise<boolean> => {
    attempts += 1;
    try {
      await deps.checkDaemon();
    } catch (error) {
      // The first offline check waits for a reconnect retry. If that retry
      // still cannot reach the daemon, the offline window is usable and must
      // not stay blocked forever.
      const final = attempts > 1;
      if (final) restored = true;
      deps.onOffline(error, final);
      return restored;
    }
    try {
      await deps.restore();
    } catch (error) {
      // The daemon is reachable but workspace restoration failed; release the
      // tray block so choices still work in the usable window.
      restored = true;
      deps.onFailure(error);
      return true;
    }
    settled = true;
    restored = true;
    try {
      await deps.onReady();
    } catch {
      // Post-restore startup is best-effort; the window remains usable.
    }
    return true;
  };

  const run = (): Promise<boolean> => {
    if (settled) return Promise.resolve(true);
    if (running) {
      rerun = true;
      return running;
    }
    const task = (async () => {
      let result = false;
      do {
        rerun = false;
        result = await attempt();
      } while (rerun && !settled);
      return result;
    })().finally(() => {
      running = null;
      if (rerun && !settled) {
        rerun = false;
        void run().catch(() => {});
      }
    });
    running = task;
    return task;
  };

  return {
    isRestored: () => restored,
    run,
  };
}

export interface SelectionEpochGuard {
  /** True while the selection epoch captured at window start is unchanged. */
  unchanged: () => boolean;
}

/** Capture the window's starting selection epoch and re-check it before startup writes. */
export function createSelectionEpochGuard(
  startupEpoch: number,
  selectionEpoch: () => number,
): SelectionEpochGuard {
  return {
    unchanged: () => selectionEpoch() === startupEpoch,
  };
}

export interface StartupSelectionDeps {
  /** Selection epoch recorded when the window started. */
  startupEpoch: number;
  selectionEpoch: () => number;
  /** Shared window-start guard; recreated from startupEpoch when omitted. */
  selectionGuard?: SelectionEpochGuard;
  hasTrayRequest: () => boolean;
  routeWorkspace: string | null;
  currentWorkspace: () => string;
  openWorkspace: (path: string) => Promise<void>;
  startupCandidates: () => string[];
  hasSession: (sessionId: string) => boolean;
  currentSession: () => string | null;
  switchSession: (sessionId: string) => Promise<void>;
  newDraft: () => void;
}

export interface StartupSelection {
  /** Apply the routed workspace unless the user or tray selected something since startup. */
  restoreWorkspace: () => Promise<void>;
  /** Apply the startup session or draft unless the user or tray selected something since startup. */
  applyStartupSession: () => Promise<void>;
}

export function createStartupSelection(deps: StartupSelectionDeps): StartupSelection {
  const guard =
    deps.selectionGuard ?? createSelectionEpochGuard(deps.startupEpoch, deps.selectionEpoch);
  const superseded = () => !guard.unchanged() || deps.hasTrayRequest();
  return {
    async restoreWorkspace() {
      const route = deps.routeWorkspace?.trim() ?? "";
      if (!route || route === deps.currentWorkspace() || superseded()) return;
      await deps.openWorkspace(route);
    },
    async applyStartupSession() {
      if (superseded()) return;
      const linked = deps.startupCandidates().find((candidate) => deps.hasSession(candidate));
      if (linked && linked !== deps.currentSession()) {
        if (superseded()) return;
        await deps.switchSession(linked);
      } else if (!linked) {
        if (superseded()) return;
        deps.newDraft();
      }
    },
  };
}

export interface DaemonReconnectDeps {
  startupGate: { run: () => Promise<boolean> };
  traySessions: { drain: () => Promise<boolean> };
  invalidate: () => void;
}

export function withDaemonReconnect<T extends object>(
  hooks: T,
  deps: DaemonReconnectDeps,
): T & { onDaemonConnectionChanged: (online: boolean) => void } {
  return {
    ...hooks,
    onDaemonConnectionChanged: (online: boolean) => {
      deps.invalidate();
      if (online) {
        void deps.startupGate.run();
        void deps.traySessions.drain();
      }
    },
  };
}
