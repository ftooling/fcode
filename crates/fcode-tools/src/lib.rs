// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Repository tools: hash-anchored edits, search, worktrees, and policy.

pub mod error;
pub mod git_scan;
pub mod hash_edit;
pub mod policy;
pub mod sandbox;
pub mod search;
pub mod worktree;

pub use error::ToolsError;
pub use hash_edit::{
    AnchoredFile, EditOp, EditReceipt, HASH_CHARS, HashAnchor, MAX_FILE_BYTES, apply_edits,
    apply_edits_with_bytes, line_hash, read_anchored, read_anchored_with_bytes,
};
pub use policy::{Access, AllowlistEntry, HardDenySet, Policy, resolve_path, save_policy_file};
pub use sandbox::{SandboxKind, SandboxPolicy, apply, landlock_supported};
pub use search::{
    DEFAULT_SEARCH_LIMIT, MAX_SEARCH_FILE_BYTES, MAX_SEARCH_LIMIT, SearchEngine, SearchHit,
    SearchKind,
};
pub use worktree::{
    Worktree, WorktreeApplication, WorktreeApproval, WorktreeDiff, WorktreeInspection,
    WorktreeManager, WorktreeState,
};

/// Package identifier for this crate.
pub const CRATE_NAME: &str = "fcode-tools";
