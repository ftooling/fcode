// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Thin barrel for the modularised daemon API actions.
//!
//! The implementation lives in focused sibling modules; this file re-exports
//! every public symbol so existing `./state/actions` imports keep working.

export * from "./actions-context";
export * from "./actions-settings";
export * from "./actions-workspace";
export * from "./actions-session";
export * from "./actions-vertical";
