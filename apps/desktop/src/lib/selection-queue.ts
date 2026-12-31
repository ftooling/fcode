// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Serialized coordinator for workspace, environment, and session changes.
//!
//! Workspace, environment, and session mutations run one at a time. Startup
//! restoration steps are lower priority: a newer explicit user choice cancels
//! any waiting restoration step and then runs immediately. Cancelled tasks
//! observe their token after each await and return before mutating state.

export type SelectionScope = "workspace" | "environment" | "session";
export type SelectionSource = "user" | "startup";

export interface SelectionContext {
  /** Whether this task belongs to an explicit user choice or restoration. */
  readonly source: SelectionSource;
  /** Selection areas this task may change. */
  readonly scopes: readonly SelectionScope[];
  /** True once a newer explicit user choice superseded this task. */
  cancelled: () => boolean;
}

export interface SelectionTaskOptions {
  scope: SelectionScope | readonly SelectionScope[];
  /** Return true when an external guard (epoch/tray state) superseded the task. */
  guard?: () => boolean;
}

export interface SelectionQueue {
  /**
   * Run an explicit user change immediately, superseding startup restoration.
   * Explicit user changes stay ordered behind each other.
   */
  runUser<T>(
    options: SelectionTaskOptions,
    task: (context: SelectionContext) => T | Promise<T>,
  ): Promise<T>;
  /** Run a lower-priority restoration step that a user choice may replace. */
  runStartup<T>(
    options: SelectionTaskOptions,
    task: (context: SelectionContext) => T | Promise<T>,
  ): Promise<T | undefined>;
  /** Cancel waiting restoration work for a synchronous user choice. */
  noteUserChoice: (scope?: SelectionScope) => void;
  /** Whether a user task is active or waiting in the queue. */
  hasUserTask: () => boolean;
  /** Whether no task is currently executing or waiting. */
  isIdle: () => boolean;
}

interface QueuedTask {
  kind: SelectionSource;
  scopes: readonly SelectionScope[];
  token: { cancelled: boolean };
  guard?: () => boolean;
  execute: (context: SelectionContext) => unknown;
  resolve: (value: unknown) => void;
  reject: (error: unknown) => void;
  settled: boolean;
}

function scopesOf(options: SelectionTaskOptions): readonly SelectionScope[] {
  return Array.isArray(options.scope) ? [...options.scope] : [options.scope as SelectionScope];
}

function isPromiseLike(value: unknown): value is PromiseLike<unknown> {
  return Boolean(
    value &&
      (typeof value === "object" || typeof value === "function") &&
      typeof (value as { then?: unknown }).then === "function",
  );
}

function touchesScope(task: QueuedTask, scope: SelectionScope): boolean {
  return task.scopes.includes(scope);
}

export function createSelectionQueue(): SelectionQueue {
  let active: QueuedTask | null = null;
  const pending: QueuedTask[] = [];
  const running = new Set<QueuedTask>();
  let pumping = false;

  const settle = (task: QueuedTask, ok: boolean, value: unknown): void => {
    if (task.settled) return;
    task.settled = true;
    if (ok) task.resolve(value);
    else task.reject(value);
  };

  const isCancelled = (task: QueuedTask): boolean =>
    task.token.cancelled || Boolean(task.guard?.());

  const contextFor = (task: QueuedTask): SelectionContext => ({
    source: task.kind,
    scopes: task.scopes,
    cancelled: () => isCancelled(task),
  });

  const finish = (task: QueuedTask, ok: boolean, value: unknown): void => {
    running.delete(task);
    settle(task, ok, value);
    if (active === task) {
      active = null;
      pump();
    }
  };

  const start = (task: QueuedTask): void => {
    running.add(task);
    active = task;
    if (isCancelled(task)) {
      finish(task, true, undefined);
      return;
    }
    let result: unknown;
    try {
      result = task.execute(contextFor(task));
    } catch (error) {
      finish(task, false, error);
      return;
    }
    if (isPromiseLike(result)) {
      Promise.resolve(result).then(
        (value) => finish(task, true, value),
        (error) => finish(task, false, error),
      );
      return;
    }
    finish(task, true, result);
  };

  function pump(): void {
    if (pumping) return;
    pumping = true;
    try {
      while (!active && pending.length > 0) {
        const task = pending.shift()!;
        if (isCancelled(task)) {
          settle(task, true, undefined);
          continue;
        }
        start(task);
      }
    } finally {
      pumping = false;
    }
  }

  const cancelPending = (matches: (task: QueuedTask) => boolean): void => {
    for (let index = pending.length - 1; index >= 0; index -= 1) {
      const task = pending[index]!;
      if (!matches(task)) continue;
      pending.splice(index, 1);
      task.token.cancelled = true;
      settle(task, true, undefined);
    }
  };

  const supersedeActive = (matches: (task: QueuedTask) => boolean): void => {
    if (!active || !matches(active)) return;
    const task = active;
    task.token.cancelled = true;
    active = null;
    // Resolve the cancelled caller right away; the detached task still checks
    // its token after its current await before touching state.
    settle(task, true, undefined);
    pump();
  };

  const enqueue = <T>(
    kind: SelectionSource,
    options: SelectionTaskOptions,
    task: (context: SelectionContext) => T | Promise<T>,
  ): Promise<T | undefined> => {
    const entry: QueuedTask = {
      kind,
      scopes: scopesOf(options),
      token: { cancelled: false },
      guard: options.guard,
      execute: task as (context: SelectionContext) => unknown,
      resolve: () => {},
      reject: () => {},
      settled: false,
    };
    const promise = new Promise<T | undefined>((resolve, reject) => {
      entry.resolve = resolve as (value: unknown) => void;
      entry.reject = reject;
    });

    if (kind === "user") {
      // A newer explicit choice replaces waiting restoration work.
      cancelPending((waiting) => waiting.kind === "startup");
      supersedeActive((running) => running.kind === "startup");
    } else if (active?.kind === "user" || pending.some((waiting) => waiting.kind === "user")) {
      // A restoration step queued after an explicit user choice must not run.
      entry.token.cancelled = true;
      settle(entry, true, undefined);
      return promise;
    }

    pending.push(entry);
    pump();
    return promise;
  };

  return {
    runUser<T>(
      options: SelectionTaskOptions,
      task: (context: SelectionContext) => T | Promise<T>,
    ): Promise<T> {
      return enqueue("user", options, task) as Promise<T>;
    },
    runStartup<T>(
      options: SelectionTaskOptions,
      task: (context: SelectionContext) => T | Promise<T>,
    ): Promise<T | undefined> {
      return enqueue("startup", options, task);
    },
    noteUserChoice(scope?: SelectionScope): void {
      // Waiting restoration work never runs after a synchronous user choice.
      cancelPending((waiting) => waiting.kind === "startup");
      supersedeActive((running) => running.kind === "startup");
      if (scope) {
        // A synchronous choice (for example New session) supersedes queued
        // work touching the same area, even when that work came from a user.
        cancelPending((waiting) => touchesScope(waiting, scope));
        supersedeActive(
          (running) => running.kind === "user" && touchesScope(running, scope),
        );
      } else {
        cancelPending(() => true);
        supersedeActive((running) => running.kind === "user");
      }
    },
    hasUserTask(): boolean {
      return active?.kind === "user" || pending.some((waiting) => waiting.kind === "user");
    },
    isIdle: () => active === null && pending.length === 0 && running.size === 0,
  };
}

export const selectionQueue = createSelectionQueue();
