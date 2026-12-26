// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Tool failures.

use crate::hash_edit::HashAnchor;

/// Errors surfaced by repository tools.
#[derive(Debug, thiserror::Error)]
pub enum ToolsError {
    /// Filesystem failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// The file is not valid UTF-8.
    #[error("file is not valid UTF-8: {0}")]
    NotUtf8(String),
    /// The file exceeds the read/edit limit.
    #[error("file is {size} bytes, limit is {limit}")]
    TooLarge {
        /// Observed size.
        size: u64,
        /// Hard limit.
        limit: u64,
    },
    /// The anchor no longer matches the current line.
    #[error("stale anchor {expected}: current line hashes to {actual}")]
    StaleAnchor {
        /// Anchor supplied by the client.
        expected: HashAnchor,
        /// Hash of the current line.
        actual: String,
    },
    /// The anchor line is outside the file.
    #[error("line {line} is outside 1..={max}")]
    LineOutOfRange {
        /// Requested line.
        line: u32,
        /// Highest valid line.
        max: u32,
    },
    /// Two edits target the same line.
    #[error("multiple edits target line {0}")]
    DuplicateEdit(u32),
    /// The anchor string is malformed.
    #[error("invalid anchor: {0}")]
    InvalidAnchor(String),
    /// The edit set is empty.
    #[error("edit set is empty")]
    EmptyEdit,
    /// Repository traversal failed.
    #[error("search walk failed: {0}")]
    Walk(String),
    /// The search query is empty.
    #[error("invalid query: {0}")]
    InvalidQuery(String),
    /// No git repository was found.
    #[error("not a git repository: {0}")]
    NotRepository(String),
    /// A git command failed.
    #[error("git failed: {0}")]
    Git(String),
    /// A worktree path or branch already exists.
    #[error("worktree already exists: {0}")]
    WorktreeConflict(String),
    /// The worktree name is invalid.
    #[error("invalid worktree name: {0}")]
    InvalidWorktreeName(String),
    /// A git revision argument is unsafe or malformed.
    #[error("invalid git revision: {0}")]
    InvalidRevision(String),
    /// The worktree does not exist.
    #[error("worktree not found: {0}")]
    WorktreeNotFound(String),
    /// The worktree has uncommitted changes and requires explicit force.
    #[error(
        "worktree `{0}` has uncommitted changes: {1}; review, commit, or pass force to discard them"
    )]
    WorktreeDirty(String, String),
    /// A worktree patch needs explicit human approval before it may be applied.
    #[error("worktree `{0}` patch requires explicit human approval after diff review")]
    WorktreeApprovalRequired(String),
    /// The operating-system sandbox is unavailable on this host.
    #[error("sandbox unavailable: {0}")]
    SandboxUnavailable(String),
    /// Applying the sandbox failed.
    #[error("sandbox error: {0}")]
    Sandbox(String),
    /// The policy gate denied an operation.
    #[error("policy denied: {0}")]
    PolicyDenied(String),
}
