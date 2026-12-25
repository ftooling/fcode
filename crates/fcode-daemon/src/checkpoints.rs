// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Durable pre-edit file checkpoints used by `/undo` and Desktop diff review.
//!
//! The dispatcher writes the previous file bytes before every mutation. A
//! checkpoint is scoped by session, turn, and tool call, so reverting is exact
//! and cannot touch a file that was not edited by that call.

use std::path::{Component, Path, PathBuf};

use fcode_protocol::{SessionId, ToolCallId, TurnId};
use serde::{Deserialize, Serialize};

/// Maximum checkpointed file size (16 MiB, matching the edit engine).
pub const MAX_CHECKPOINT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Meta {
    path: String,
    existed: bool,
    bytes: u64,
    /// Canonical repository root captured when this checkpoint was written.
    /// Legacy records omit it and fall back to the revert workspace argument.
    #[serde(default)]
    root: Option<String>,
}

/// One checkpointed turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointTurn {
    /// Turn identifier.
    pub turn_id: String,
    /// Number of tool calls that changed files.
    pub calls: usize,
    /// Workspace-relative paths touched by this turn.
    pub files: Vec<String>,
}

/// Canonicalize a locally selected workspace path and verify it stays inside
/// the canonical session workspace root.
///
/// # Errors
///
/// Returns a message when either path cannot be canonicalized or when the
/// selection escapes the workspace root.
pub fn canonicalize_workspace_selection(root: &Path, selected: &Path) -> Result<PathBuf, String> {
    let root =
        dunce::canonicalize(root).map_err(|error| format!("workspace canonicalize: {error}"))?;
    let selected = dunce::canonicalize(selected)
        .map_err(|error| format!("active repository canonicalize: {error}"))?;
    if selected != root && !selected.starts_with(&root) {
        return Err(format!(
            "active repository `{}` escapes workspace root `{}`",
            selected.display(),
            root.display()
        ));
    }
    Ok(selected)
}

/// Checkpoint root scoped to one data directory.
#[derive(Debug, Clone)]
pub struct CheckpointStore {
    root: PathBuf,
}

impl CheckpointStore {
    /// Build a store rooted at `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Build the default store under the fcode data directory.
    #[must_use]
    pub fn default_store() -> Self {
        Self::new(crate::schedule::data_dir().join("checkpoints"))
    }

    /// Root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn session_dir(&self, session: SessionId) -> PathBuf {
        self.root.join(session.to_string())
    }

    fn turn_dir(&self, session: SessionId, turn: TurnId) -> PathBuf {
        self.session_dir(session).join(turn.to_string())
    }

    fn call_dir(&self, session: SessionId, turn: TurnId, call: ToolCallId) -> PathBuf {
        self.turn_dir(session, turn).join(call.to_string())
    }

    /// Persist the pre-image before a write. Relative paths are validated so a
    /// checkpoint can never escape the workspace on revert.
    ///
    /// # Errors
    ///
    /// Returns a message when the path is outside the workspace, the file is
    /// too large, or the checkpoint cannot be written.
    #[allow(clippy::too_many_arguments)]
    pub fn save(
        &self,
        session: SessionId,
        turn: TurnId,
        call: ToolCallId,
        workspace: &Path,
        path: &Path,
        existed: bool,
        old: &[u8],
    ) -> Result<(), String> {
        if old.len() > MAX_CHECKPOINT_BYTES {
            return Err(format!(
                "checkpoint is {} bytes; limit is {MAX_CHECKPOINT_BYTES}",
                old.len()
            ));
        }
        let relative = path
            .strip_prefix(workspace)
            .map_err(|_| "checkpoint path is outside the workspace".to_string())?;
        if relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err("checkpoint path contains a forbidden component".to_string());
        }
        let root_identity = dunce::canonicalize(workspace)
            .map_err(|error| format!("workspace canonicalize: {error}"))?
            .display()
            .to_string();
        let dir = self.call_dir(session, turn, call);
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let meta = Meta {
            path: relative.display().to_string(),
            existed,
            bytes: old.len() as u64,
            root: Some(root_identity),
        };
        std::fs::write(
            dir.join("meta.json"),
            serde_json::to_vec_pretty(&meta).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        if existed {
            let path = dir.join("old.bin");
            std::fs::write(&path, old).map_err(|error| error.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
        Ok(())
    }

    /// Checkpointed turns for a session, oldest first.
    #[must_use]
    pub fn turns(&self, session: SessionId) -> Vec<CheckpointTurn> {
        let Ok(entries) = std::fs::read_dir(self.session_dir(session)) else {
            return Vec::new();
        };
        let mut turns = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| {
                let turn_id = entry.file_name().to_string_lossy().to_string();
                let mut files = Vec::new();
                let mut calls = 0;
                if let Ok(calls_dir) = std::fs::read_dir(entry.path()) {
                    for call in calls_dir.flatten() {
                        let Ok(meta) = std::fs::read_to_string(call.path().join("meta.json"))
                        else {
                            continue;
                        };
                        if let Ok(meta) = serde_json::from_str::<Meta>(&meta) {
                            calls += 1;
                            files.push(meta.path);
                        }
                    }
                }
                (calls > 0).then_some(CheckpointTurn {
                    turn_id,
                    calls,
                    files,
                })
            })
            .collect::<Vec<_>>();
        turns.sort_by(|left, right| left.turn_id.cmp(&right.turn_id));
        turns
    }

    /// Restore the selected turn: every call in the reverse of its write order.
    ///
    /// All selected checkpoints are validated before any file on disk is
    /// mutated, so a multi-call turn fails atomically when one checkpoint does
    /// not belong to the canonical workspace.
    ///
    /// # Errors
    ///
    /// Returns a message when the turn is unknown, the workspace cannot be
    /// canonicalized, a checkpoint root or path is unsafe, or a restore write
    /// fails.
    pub fn revert(
        &self,
        session: SessionId,
        turn: Option<TurnId>,
        call: Option<ToolCallId>,
        workspace: &Path,
    ) -> Result<Vec<String>, String> {
        let workspace = dunce::canonicalize(workspace)
            .map_err(|error| format!("workspace canonicalize: {error}"))?;
        let turn = match turn {
            Some(turn) => turn,
            None => {
                let turns = self.turns(session);
                let last = turns
                    .last()
                    .ok_or_else(|| "no checkpointed turn for this session".to_string())?;
                last.turn_id
                    .parse::<TurnId>()
                    .map_err(|error| error.to_string())?
            }
        };
        let turn_dir = self.turn_dir(session, turn);
        let calls = match call {
            Some(call) => vec![self.call_dir(session, turn, call)],
            None => {
                let mut calls = std::fs::read_dir(&turn_dir)
                    .map_err(|error| format!("read checkpoints: {error}"))?
                    .flatten()
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                    .map(|entry| entry.path())
                    .collect::<Vec<_>>();
                calls.sort();
                calls.reverse();
                calls
            }
        };
        let mut pending = Vec::new();
        for dir in calls {
            let meta_path = dir.join("meta.json");
            let Ok(text) = std::fs::read_to_string(&meta_path) else {
                continue;
            };
            let meta: Meta = serde_json::from_str(&text).map_err(|error| error.to_string())?;
            if let Some(recorded_root) = meta.root.as_deref() {
                let recorded_root = Path::new(recorded_root);
                if recorded_root != workspace {
                    return Err(format!(
                        "checkpoint root `{}` does not match workspace `{}`",
                        recorded_root.display(),
                        workspace.display()
                    ));
                }
                let recorded_canonical = dunce::canonicalize(recorded_root).map_err(|error| {
                    format!(
                        "checkpoint root `{}` is unavailable: {error}",
                        recorded_root.display()
                    )
                })?;
                if recorded_canonical != recorded_root {
                    return Err(format!(
                        "checkpoint root `{}` now resolves to `{}`",
                        recorded_root.display(),
                        recorded_canonical.display()
                    ));
                }
            }
            let target = validate_revert_target(&workspace, &meta)?;
            let old = if meta.existed {
                Some(
                    std::fs::read(dir.join("old.bin"))
                        .map_err(|error| format!("read checkpoint: {error}"))?,
                )
            } else {
                None
            };
            pending.push(PendingRevert {
                target,
                relative: meta.path,
                existed: meta.existed,
                old,
            });
        }
        if pending.is_empty() {
            return Err("the selected turn has no file checkpoints".to_string());
        }
        let mut reverted = Vec::with_capacity(pending.len());
        for item in pending {
            if let Some(parent) = item.target.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                let canonical_parent = dunce::canonicalize(parent)
                    .map_err(|error| format!("checkpoint parent: {error}"))?;
                if !canonical_parent.starts_with(&workspace) {
                    return Err(format!(
                        "checkpoint parent `{}` escapes the workspace",
                        parent.display()
                    ));
                }
            }
            if item.existed {
                let old = item
                    .old
                    .ok_or_else(|| "checkpoint bytes were not validated".to_string())?;
                std::fs::write(&item.target, old).map_err(|error| error.to_string())?;
            } else if item.target.exists() {
                std::fs::remove_file(&item.target).map_err(|error| error.to_string())?;
            }
            reverted.push(item.relative);
        }
        Ok(reverted)
    }

    /// Remove all checkpoints for one session.
    ///
    /// # Errors
    ///
    /// Returns an IO error when a checkpoint remains.
    pub fn clear(&self, session: SessionId) -> Result<(), String> {
        let dir = self.session_dir(session);
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

struct PendingRevert {
    target: PathBuf,
    relative: String,
    existed: bool,
    old: Option<Vec<u8>>,
}

fn validate_revert_target(workspace: &Path, meta: &Meta) -> Result<PathBuf, String> {
    let target = workspace.join(&meta.path);
    let relative = target
        .strip_prefix(workspace)
        .map_err(|_| format!("checkpoint path `{}` is unsafe", meta.path))?;
    if relative.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(format!("checkpoint path `{}` is unsafe", meta.path));
    }
    if let Some(parent) = target.parent() {
        // Pre-validation must not create directories. Walk up to the nearest
        // existing ancestor and require it to canonicalize inside the root so
        // an existing symlink component cannot redirect the restore.
        let mut ancestor = Some(parent);
        while let Some(path) = ancestor {
            match std::fs::symlink_metadata(path) {
                Ok(_) => {
                    let canonical_ancestor = dunce::canonicalize(path).map_err(|error| {
                        format!("checkpoint parent `{}`: {error}", path.display())
                    })?;
                    if !canonical_ancestor.starts_with(workspace) {
                        return Err(format!(
                            "checkpoint parent `{}` escapes the workspace",
                            parent.display()
                        ));
                    }
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    ancestor = path.parent();
                }
                Err(error) => {
                    return Err(format!("checkpoint parent `{}`: {error}", path.display()));
                }
            }
        }
    }
    if let Ok(metadata) = std::fs::symlink_metadata(&target) {
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "checkpoint target `{}` is a symlink",
                target.display()
            ));
        }
        let canonical_target =
            dunce::canonicalize(&target).map_err(|error| format!("checkpoint target: {error}"))?;
        if !canonical_target.starts_with(workspace) {
            return Err(format!(
                "checkpoint target `{}` escapes the workspace",
                target.display()
            ));
        }
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> (SessionId, TurnId, ToolCallId) {
        (SessionId::new(), TurnId::new(), ToolCallId::new())
    }

    #[test]
    fn save_and_revert_restores_old_bytes_and_removes_new_files() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("repo");
        std::fs::create_dir_all(&workspace).expect("workspace");
        std::fs::write(workspace.join("edit.txt"), "before\n").expect("seed");
        let store = CheckpointStore::new(temp.path().join("checkpoints"));
        let (session, turn, call) = ids();
        store
            .save(
                session,
                turn,
                call,
                &workspace,
                &workspace.join("edit.txt"),
                true,
                b"before\n",
            )
            .expect("save");
        let (_, _, call2) = ids();
        store
            .save(
                session,
                turn,
                call2,
                &workspace,
                &workspace.join("new.txt"),
                false,
                b"",
            )
            .expect("save new");
        std::fs::write(workspace.join("edit.txt"), "after\n").expect("edit");
        std::fs::write(workspace.join("new.txt"), "created\n").expect("create");
        let turns = store.turns(session);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].calls, 2);
        let reverted = store
            .revert(session, Some(turn), None, &workspace)
            .expect("revert");
        assert_eq!(reverted.len(), 2);
        assert_eq!(
            std::fs::read_to_string(workspace.join("edit.txt")).expect("read"),
            "before\n"
        );
        assert!(!workspace.join("new.txt").exists());
    }

    #[test]
    fn paths_outside_the_workspace_are_rejected() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("repo");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let store = CheckpointStore::new(temp.path().join("checkpoints"));
        let (session, turn, call) = ids();
        let outside = temp.path().join("outside.txt");
        let error = store
            .save(session, turn, call, &workspace, &outside, true, b"x")
            .expect_err("outside");
        assert!(error.contains("outside the workspace"));
    }

    #[test]
    fn legacy_checkpoint_without_root_falls_back_to_current_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("repo");
        std::fs::create_dir_all(&workspace).expect("workspace");
        std::fs::write(workspace.join("legacy.txt"), "after\n").expect("after");
        let store = CheckpointStore::new(temp.path().join("checkpoints"));
        let session = SessionId::new();
        let turn = TurnId::new();
        let call = ToolCallId::new();
        let dir = store.call_dir(session, turn, call);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join("meta.json"),
            br#"{"path":"legacy.txt","existed":true,"bytes":7}"#,
        )
        .expect("meta");
        std::fs::write(dir.join("old.bin"), "before\n").expect("old");
        let reverted = store
            .revert(session, Some(turn), None, &workspace)
            .expect("legacy revert");
        assert_eq!(reverted, vec!["legacy.txt".to_string()]);
        assert_eq!(
            std::fs::read_to_string(workspace.join("legacy.txt")).expect("read"),
            "before\n"
        );
    }

    #[test]
    fn revert_refuses_mismatched_captured_root_without_touching_sibling_repo() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo_a = temp.path().join("repo-a");
        let repo_b = temp.path().join("repo-b");
        std::fs::create_dir_all(&repo_a).expect("repo a");
        std::fs::create_dir_all(&repo_b).expect("repo b");
        std::fs::write(repo_a.join("target.txt"), "after\n").expect("a after");
        std::fs::write(repo_b.join("target.txt"), "baseline b\n").expect("b baseline");
        let store = CheckpointStore::new(temp.path().join("checkpoints"));
        let (session, turn, call) = ids();
        store
            .save(
                session,
                turn,
                call,
                &repo_a,
                &repo_a.join("target.txt"),
                true,
                b"baseline a\n",
            )
            .expect("save repo a");

        let error = store
            .revert(session, Some(turn), None, &repo_b)
            .expect_err("switching repos must not redirect undo");
        assert!(error.contains("does not match workspace"), "{error}");
        assert_eq!(
            std::fs::read_to_string(repo_b.join("target.txt")).expect("b read"),
            "baseline b\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo_a.join("target.txt")).expect("a read"),
            "after\n"
        );

        store
            .revert(session, Some(turn), None, &repo_a)
            .expect("revert original repo");
        assert_eq!(
            std::fs::read_to_string(repo_a.join("target.txt")).expect("a restored"),
            "baseline a\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo_b.join("target.txt")).expect("b unchanged"),
            "baseline b\n"
        );
    }

    #[test]
    fn save_rejects_a_workspace_that_cannot_be_canonicalized() {
        let temp = tempfile::tempdir().expect("tempdir");
        let missing = temp.path().join("missing-workspace");
        let store = CheckpointStore::new(temp.path().join("checkpoints"));
        let (session, turn, call) = ids();
        let error = store
            .save(
                session,
                turn,
                call,
                &missing,
                &missing.join("target.txt"),
                true,
                b"old\n",
            )
            .expect_err("canonicalize failure must fail closed");
        assert!(error.contains("workspace canonicalize"), "{error}");
        assert!(!store.call_dir(session, turn, call).exists());
    }

    #[test]
    fn multi_call_turn_with_mixed_roots_is_reverted_atomically() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo_a = temp.path().join("repo-a");
        let repo_b = temp.path().join("repo-b");
        std::fs::create_dir_all(&repo_a).expect("repo a");
        std::fs::create_dir_all(&repo_b).expect("repo b");
        std::fs::write(repo_a.join("a.txt"), "a-after\n").expect("a after");
        std::fs::write(repo_b.join("b.txt"), "b-after\n").expect("b after");
        let store = CheckpointStore::new(temp.path().join("checkpoints"));
        let (session, turn, call_a) = ids();
        let call_b = ToolCallId::new();
        store
            .save(
                session,
                turn,
                call_a,
                &repo_a,
                &repo_a.join("a.txt"),
                true,
                b"a-before\n",
            )
            .expect("save a");
        store
            .save(
                session,
                turn,
                call_b,
                &repo_b,
                &repo_b.join("b.txt"),
                true,
                b"b-before\n",
            )
            .expect("save b");

        let error = store
            .revert(session, Some(turn), None, &repo_a)
            .expect_err("mixed roots must fail the whole turn");
        assert!(error.contains("does not match workspace"), "{error}");
        assert_eq!(
            std::fs::read_to_string(repo_a.join("a.txt")).expect("a read"),
            "a-after\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo_b.join("b.txt")).expect("b read"),
            "b-after\n"
        );
    }

    #[test]
    fn reverting_a_single_call_keeps_sibling_edits() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("repo");
        std::fs::create_dir_all(&workspace).expect("workspace");
        std::fs::write(workspace.join("a.txt"), "a0\n").expect("a");
        std::fs::write(workspace.join("b.txt"), "b0\n").expect("b");
        let store = CheckpointStore::new(temp.path().join("checkpoints"));
        let (session, turn, call_a) = ids();
        let call_b = ToolCallId::new();
        store
            .save(
                session,
                turn,
                call_a,
                &workspace,
                &workspace.join("a.txt"),
                true,
                b"a0\n",
            )
            .expect("save a");
        store
            .save(
                session,
                turn,
                call_b,
                &workspace,
                &workspace.join("b.txt"),
                true,
                b"b0\n",
            )
            .expect("save b");
        std::fs::write(workspace.join("a.txt"), "a1\n").expect("edit a");
        std::fs::write(workspace.join("b.txt"), "b1\n").expect("edit b");
        store
            .revert(session, Some(turn), Some(call_a), &workspace)
            .expect("revert a");
        assert_eq!(
            std::fs::read_to_string(workspace.join("a.txt")).expect("a"),
            "a0\n"
        );
        assert_eq!(
            std::fs::read_to_string(workspace.join("b.txt")).expect("b"),
            "b1\n"
        );
    }
}

#[cfg(all(test, unix))]
mod symlink_tests {
    use super::*;

    #[test]
    fn revert_rejects_a_symlinked_parent_that_escapes_the_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("repo");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let outside = temp.path().join("outside.txt");
        std::fs::write(&outside, "outside\n").expect("outside");
        std::os::unix::fs::symlink(temp.path(), workspace.join("link")).expect("symlink");
        let store = CheckpointStore::new(temp.path().join("checkpoints"));
        let session = SessionId::new();
        let turn = TurnId::new();
        let call = ToolCallId::new();
        let dir = store.call_dir(session, turn, call);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join("meta.json"),
            serde_json::to_vec(&Meta {
                path: "link/outside.txt".to_string(),
                existed: true,
                bytes: 8,
                root: None,
            })
            .expect("meta"),
        )
        .expect("meta write");
        std::fs::write(dir.join("old.bin"), "safe\n").expect("old");
        let error = store
            .revert(session, Some(turn), None, &workspace)
            .expect_err("symlink escape");
        assert!(error.contains("escapes the workspace"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&outside).expect("outside read"),
            "outside\n"
        );
    }
}
