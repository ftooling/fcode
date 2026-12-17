// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Prompt cursor editing and slash-command matching.
//!
//! The editing methods live on [`AppState`](super::state::AppState); this
//! module is the single owner of the cursor contract so the event loop and
//! tests share one implementation.
