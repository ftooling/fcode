// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Conflict-safe git worktree lifecycle.
//!
//! Repository discovery uses `gix`; creating/removing worktrees stays on the
//! system `git` CLI because it is a complex write with lock handling.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};

use crate::error::ToolsError;

/// Builtin diff drivers only: never execute `diff.external` or `diff.*.textconv`
/// commands from repository configuration when building a reviewable patch.
/// Rename detection is off so every new path in the patch carries its own
/// `new file mode` header: a metadata-only rename patch would otherwise hide
/// a symlink or submodule entry from the patch validator.
const DIFF_SAFETY: &[&str] = &[
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-renames",
];

#[cfg(windows)]
const NULL_DEV: &str = "NUL";
#[cfg(not(windows))]
const NULL_DEV: &str = "/dev/null";

/// Lifecycle state reported for a listed worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeState {
    /// Readable worktree on its branch.
    Ready,
    /// Readable worktree with a detached `HEAD`.
    Detached,
    /// Path is missing or pruned; only the branch or administrative entry remains.
    Stale,
    /// Worktree path exists but git cannot inspect it.
    Unreadable,
}

impl WorktreeState {
    /// Stable lowercase state name used in JSON output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Detached => "detached",
            Self::Stale => "stale",
            Self::Unreadable => "unreadable",
        }
    }

    /// Whether `git status` and `git rev-parse` succeeded for this state.
    #[must_use]
    pub fn is_readable(self) -> bool {
        matches!(self, Self::Ready | Self::Detached)
    }
}

/// One managed worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// Short name.
    pub name: String,
    /// Absolute path.
    pub path: PathBuf,
    /// Branch created for the worktree, or empty when detached.
    pub branch: String,
    /// Whether the worktree is on a detached `HEAD`.
    pub detached: bool,
    /// Full commit id `HEAD` resolved to when this entry was listed, or empty
    /// when the enumeration could not determine it.
    pub head: String,
}

/// Inspection result for one managed worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInspection {
    /// Short name.
    pub name: String,
    /// Absolute worktree path.
    pub path: PathBuf,
    /// `fcode/<name>` branch, or empty when detached.
    pub branch: String,
    /// Whether the worktree is on a detached `HEAD`.
    pub detached: bool,
    /// Lifecycle state of the worktree.
    pub state: WorktreeState,
    /// Inspection error for stale or unreadable entries.
    pub error: Option<String>,
    /// Whether staged, unstaged, or untracked changes exist.
    pub dirty: bool,
    /// Whether the index differs from `HEAD`.
    pub staged: bool,
    /// Whether the working tree differs from the index.
    pub unstaged: bool,
    /// Whether untracked files exist.
    pub untracked: bool,
    /// Porcelain paths reported by git status.
    pub changed_files: Vec<String>,
    /// Current short commit id.
    pub head: String,
}

/// Reviewable diff and patch for one managed worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeDiff {
    /// Short name.
    pub name: String,
    /// Absolute worktree path.
    pub path: PathBuf,
    /// `fcode/<name>` branch, or empty when detached.
    pub branch: String,
    /// Base commit used for the comparison.
    pub base: String,
    /// Whether staged, unstaged, or untracked changes exist.
    pub dirty: bool,
    /// Whether the index differs from `HEAD`.
    pub staged: bool,
    /// Whether the working tree differs from the index.
    pub unstaged: bool,
    /// Whether untracked files exist.
    pub untracked: bool,
    /// Porcelain paths reported by git status.
    pub changed_files: Vec<String>,
    /// Untracked non-file entries skipped while building the patch.
    pub skipped_untracked: Vec<String>,
    /// Diffstat text.
    pub stat: String,
    /// Lossy UTF-8 patch text for display only.
    pub patch: String,
    /// Exact patch bytes, including untracked files.
    pub patch_bytes: Vec<u8>,
    /// Standard base64 encoding of [`Self::patch_bytes`].
    pub patch_base64: String,
    /// `sha256:<hex>` digest of [`Self::patch_bytes`], binding approval to this review.
    pub patch_digest: String,
}

/// Explicit human approval of one reviewed worktree patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorktreeApproval<'a> {
    /// Whether the human reviewer explicitly approved applying the patch.
    pub approved: bool,
    /// Digest returned with the reviewed diff (`sha256:<hex>`).
    pub patch_digest: Option<&'a str>,
}

/// Result of applying an explicitly approved worktree patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeApplication {
    /// Short name.
    pub name: String,
    /// Worktree path that supplied the patch.
    pub path: PathBuf,
    /// Branch that supplied the patch.
    pub branch: String,
    /// Whether the patch was applied.
    pub applied: bool,
    /// Files touched by the patch.
    pub changed_files: Vec<String>,
}

/// OS sandbox scope for one managed git invocation.
#[derive(Debug, Clone)]
struct GitSandbox {
    workspace: PathBuf,
    extra_writable: Vec<PathBuf>,
    /// Repository top-level paths to pass as `safe.directory`. Each was either
    /// read from the operator's own global/system git configuration or verified
    /// with the operator's own non-sandboxed git before being added, so a
    /// managed call under a different token keeps the ownership trust the user
    /// already granted without ever widening it to `*`.
    safe_directories: Vec<String>,
    /// Resolved sandbox helper, probed once per manager. Without a helper the
    /// managed calls run as plain unsandboxed git, and repository-configured
    /// programs are then contained by nothing but the `-c` overrides, so they
    /// must be re-derived from the configuration the executed call will read
    /// instead of reusing a probe from earlier in the operation.
    helper: Option<PathBuf>,
}

/// Worktree lifecycle manager.
#[derive(Debug, Clone)]
pub struct WorktreeManager {
    root: PathBuf,
    base_dir: PathBuf,
    /// `safe.directory` values read from the operator's own global/system git
    /// configuration (`*` excluded), replayed verbatim so operator trusts keep
    /// working now that managed git ignores that configuration.
    operator_safe_directories: Vec<String>,
    /// Whether the operator's own non-sandboxed git already accepts the
    /// repository root. Only then does a managed call add the repository's own
    /// paths as `safe.directory`, never widening trust to `*`.
    root_accepted: bool,
    /// Resolved sandbox helper (see `GitSandbox::helper`), probed once.
    helper: Option<PathBuf>,
}

impl WorktreeManager {
    fn sandbox(&self) -> GitSandbox {
        let mut safe_directories = self.operator_safe_directories.clone();
        if self.root_accepted {
            push_safe_directory(&mut safe_directories, canonical_safe_directory(&self.root));
            // Existing and freshly created linked worktrees share the
            // repository's ownership, so their per-worktree git directories are
            // trusted together with the root that was verified above.
            if let Ok(entries) = std::fs::read_dir(self.root.join(".git").join("worktrees")) {
                for entry in entries.flatten() {
                    push_safe_directory(
                        &mut safe_directories,
                        canonical_safe_directory(&entry.path()),
                    );
                    // git's ownership check compares the CHECKOUT, not the
                    // administration directory: an elevated Windows runner
                    // owns a managed lane as BUILTIN/Administrators while the
                    // sandboxed git runs as the runner account, and an
                    // unlisted checkout then dies as "dubious ownership". The
                    // entry's `gitdir` pointer names the checkout's `.git`,
                    // and that file's parent is the checkout itself.
                    if let Ok(pointer) = std::fs::read_to_string(entry.path().join("gitdir")) {
                        let checkout_git = PathBuf::from(pointer.trim());
                        push_safe_directory(
                            &mut safe_directories,
                            canonical_safe_directory(&checkout_git),
                        );
                        if let Some(checkout) = checkout_git.parent() {
                            push_safe_directory(
                                &mut safe_directories,
                                canonical_safe_directory(checkout),
                            );
                        }
                    }
                }
            }
        }
        GitSandbox {
            workspace: self.root.clone(),
            extra_writable: vec![self.base_dir.clone()],
            safe_directories,
            helper: self.helper.clone(),
        }
    }

    /// Discover the repository containing `path`.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::NotRepository`] when no worktree is found.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ToolsError> {
        let repository = gix::discover(path.as_ref())
            .map_err(|error| ToolsError::NotRepository(error.to_string()))?;
        let workdir = repository
            .workdir()
            .map(Path::to_path_buf)
            .ok_or_else(|| ToolsError::NotRepository("bare repository".to_string()))?;
        let common_dir = canonical_worktree_path(repository.common_dir())
            .unwrap_or_else(|_| repository.common_dir().to_path_buf());
        let root_dir = if common_dir.file_name().and_then(|name| name.to_str()) == Some(".git") {
            common_dir
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(workdir)
        } else {
            workdir
        };
        let root = canonical_worktree_path(&root_dir)?;
        let base_dir = root
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(".fcode-worktrees");
        let operator_safe_directories = operator_safe_directories();
        let root_accepted = own_git_accepts(&root);
        Ok(Self {
            root,
            base_dir,
            operator_safe_directories,
            root_accepted,
            helper: sandbox_helper(),
        })
    }

    /// Repository root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Create a worktree on a new `fcode/<name>` branch.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeConflict`] when the path or branch already
    /// exists, and [`ToolsError::Git`] when git rejects the operation.
    pub fn create(&self, name: &str, base: &str) -> Result<Worktree, ToolsError> {
        validate_name(name)?;
        validate_revision(base)?;
        let path = self.base_dir.join(name);
        if path.exists() {
            return Err(ToolsError::WorktreeConflict(format!(
                "path `{}` is already in use in the shared `.fcode-worktrees` directory; choose another name",
                path.display()
            )));
        }
        let branch = format!("fcode/{name}");
        if self.branch_exists(&branch)? {
            return Err(ToolsError::WorktreeConflict(format!(
                "branch `{branch}` already exists; remove the stale branch or choose another name"
            )));
        }
        std::fs::create_dir_all(&self.base_dir)?;
        let output = git_command(&self.root, &self.sandbox())?
            .args(["worktree", "add", "-b", &branch])
            .arg(&path)
            .arg(base)
            .output()?;
        if !output.status.success() {
            return Err(ToolsError::Git(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        let path = canonical_worktree_path(&path)?;
        Ok(Worktree {
            name: name.to_string(),
            path,
            branch,
            detached: false,
            head: String::new(),
        })
    }

    /// List worktrees created by this manager.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::Git`] when git fails.
    pub fn list(&self) -> Result<Vec<Worktree>, ToolsError> {
        let overrides = self.discover_overrides()?;
        self.list_with(&overrides)
    }

    /// List every managed worktree together with its inspection.
    ///
    /// The enumeration itself runs in the repository root and probes that
    /// repository's configuration once. Each entry is then inspected with
    /// overrides derived from the entry's own path: worktrees normally
    /// share the root's configuration, but a worktree whose `.git`
    /// pointer was replaced answers to a different repository, and
    /// commands must never be trusted to a configuration the path does
    /// not actually read.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::Git`] when the probe or the enumeration fails.
    pub fn list_inspected(&self) -> Result<Vec<WorktreeInspection>, ToolsError> {
        let overrides = self.discover_overrides()?;
        let listed = self.list_with(&overrides)?;
        Ok(listed
            .iter()
            .map(|worktree| self.inspect_entry(worktree))
            .collect())
    }

    fn discover_overrides(&self) -> Result<Vec<String>, ToolsError> {
        discover_repo_command_overrides(&self.root, &self.sandbox())
    }

    fn list_with(&self, overrides: &[String]) -> Result<Vec<Worktree>, ToolsError> {
        let output = git_command_with(&self.root, &self.sandbox(), overrides)?
            .args(["worktree", "list", "--porcelain"])
            .output()?;
        if !output.status.success() {
            return Err(ToolsError::Git(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut worktrees = Vec::new();
        let mut path = None;
        let mut branch = None;
        let mut head = None;
        let mut detached = false;
        for line in text.lines().chain(std::iter::once("")) {
            if line.is_empty() {
                if let Some(raw_path) = path.take() {
                    let resolved_path = canonical_worktree_path(Path::new(&raw_path))
                        .unwrap_or_else(|_| PathBuf::from(&raw_path));
                    if let Some(name) = resolved_path.file_name().and_then(|name| name.to_str()) {
                        worktrees.push(Worktree {
                            name: name.to_string(),
                            path: resolved_path,
                            branch: branch.take().unwrap_or_default(),
                            detached,
                            head: head.take().unwrap_or_default(),
                        });
                    }
                }
                branch = None;
                head = None;
                detached = false;
                continue;
            }
            if let Some(value) = line.strip_prefix("worktree ") {
                path = Some(value.to_string());
            } else if let Some(value) = line.strip_prefix("HEAD ")
                && !value.trim().is_empty()
            {
                head = Some(value.trim().to_string());
            } else if let Some(value) = line.strip_prefix("branch ") {
                // Strip exactly one `refs/heads/` prefix. A branch whose short
                // name itself starts with `refs/heads/` must stay distinct.
                branch = Some(
                    value
                        .strip_prefix("refs/heads/")
                        .unwrap_or(value)
                        .to_string(),
                );
            } else if line == "detached" {
                detached = true;
            }
        }
        // A pruned stale worktree leaves its `fcode/<name>` branch behind.
        // Keep it visible as a stale managed entry so it can still be removed.
        // The same call carries each branch tip, so a stale entry gets its
        // head without another read-only invocation.
        let branches = git_output_with(
            &self.root,
            &self.sandbox(),
            overrides,
            &[
                OsStr::new("for-each-ref"),
                OsStr::new("--format=%(refname:short) %(objectname)"),
                OsStr::new("refs/heads/fcode/"),
            ],
        )
        .unwrap_or_default();
        for line in branches.lines() {
            let (branch, tip) = match line.split_once(' ') {
                Some((branch, tip)) => (branch, tip.trim().to_string()),
                None => continue,
            };
            let Some(name) = branch.strip_prefix("fcode/") else {
                continue;
            };
            if validate_name(name).is_err() || worktrees.iter().any(|entry| entry.branch == branch)
            {
                continue;
            }
            let path = canonical_worktree_path(&self.base_dir.join(name))
                .unwrap_or_else(|_| self.base_dir.join(name));
            if path.exists() || worktrees.iter().any(|entry| entry.path == path) {
                continue;
            }
            worktrees.push(Worktree {
                name: name.to_string(),
                path,
                branch: branch.to_string(),
                detached: false,
                head: tip,
            });
        }
        Ok(worktrees)
    }

    /// Inspect one managed worktree without changing its index.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeNotFound`] for unmanaged entries.
    pub fn inspect(&self, name: &str) -> Result<WorktreeInspection, ToolsError> {
        let worktree = self.find_managed(name)?;
        Ok(self.inspect_entry(&worktree))
    }

    /// Produce a reviewable diff and patch for one managed worktree.
    ///
    /// The comparison starts at the merge base between the repository root
    /// `HEAD` and the worktree branch, so committed and uncommitted changes
    /// both appear. Untracked files are appended as new-file patches.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeNotFound`] for unmanaged entries and
    /// [`ToolsError::Git`] when git diff fails.
    pub fn diff(&self, name: &str) -> Result<WorktreeDiff, ToolsError> {
        // Two probes, one per repository involved. The root-side probe
        // covers the enumeration and the merge base (each is one git
        // call, and re-probing per root-side call is what once pushed a
        // two-file diff past the client timeout on a loaded runner). The
        // lane-side probe comes from the worktree's own path: every
        // command below runs there, and a lane whose `.git` pointer was
        // replaced reads a configuration the root probe cannot see.
        let overrides = self.discover_overrides()?;
        let worktree = self.find_managed_with(name, &overrides)?;
        let (inspection, lane_overrides) = self.inspect_entry_probe(&worktree);
        match inspection.state {
            WorktreeState::Stale => {
                return Err(ToolsError::Git(format!(
                    "worktree `{name}` is stale: {} does not exist",
                    worktree.path.display()
                )));
            }
            WorktreeState::Unreadable => {
                return Err(ToolsError::WorktreeUnreadable(name.to_string()));
            }
            WorktreeState::Ready | WorktreeState::Detached => {}
        }
        let lane_overrides = match lane_overrides {
            Some(overrides) => overrides,
            None => return Err(ToolsError::WorktreeUnreadable(name.to_string())),
        };
        let base = self.base_commit_with(&worktree, &overrides, &lane_overrides)?;
        let sandbox = self.sandbox();
        let untracked_args = [
            OsStr::new("ls-files"),
            OsStr::new("-z"),
            OsStr::new("--others"),
            OsStr::new("--exclude-standard"),
        ];
        let untracked_raw =
            git_bytes_output_with(&worktree.path, &sandbox, &lane_overrides, &untracked_args)?;
        let untracked: Vec<OsString> = untracked_raw
            .stdout
            .split(|byte| *byte == 0)
            .filter(|bytes| !bytes.is_empty())
            .map(os_string_from_bytes)
            .collect();
        let mut changed_args = vec![
            OsString::from("diff"),
            OsString::from("--name-only"),
            OsString::from("-z"),
        ];
        changed_args.extend(DIFF_SAFETY.iter().map(OsString::from));
        changed_args.extend([
            OsString::from("--ignore-submodules=all"),
            OsString::from(&base),
            OsString::from("--"),
        ]);
        let changed_raw = git_bytes_output_with(
            &worktree.path,
            &sandbox,
            &lane_overrides,
            &os_refs(&changed_args),
        )?;
        let changed_paths: Vec<OsString> = changed_raw
            .stdout
            .split(|byte| *byte == 0)
            .filter(|bytes| !bytes.is_empty())
            .map(os_string_from_bytes)
            .collect();
        let mut attribute_paths: Vec<&OsStr> =
            changed_paths.iter().map(OsString::as_os_str).collect();
        attribute_paths.extend(untracked.iter().map(OsString::as_os_str));
        reject_gitlink_changes(&worktree.path, &sandbox, &lane_overrides, &base, name)?;
        reject_filtered_paths(
            &worktree.path,
            &sandbox,
            &lane_overrides,
            &attribute_paths,
            name,
        )?;
        let mut changed_files: Vec<String> = changed_paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();

        let mut stat_args = vec![OsString::from("diff"), OsString::from("--stat")];
        stat_args.extend(DIFF_SAFETY.iter().map(OsString::from));
        stat_args.extend([
            OsString::from("--ignore-submodules=all"),
            OsString::from(&base),
            OsString::from("--"),
        ]);
        let mut stat = git_output_with(
            &worktree.path,
            &sandbox,
            &lane_overrides,
            &os_refs(&stat_args),
        )?;
        let mut patch_args = vec![OsString::from("diff"), OsString::from("--binary")];
        // Pin the a/ and b/ prefixes explicitly: a repository that sets
        // `diff.noprefix=true` must not make the reviewed patch name bare paths,
        // which `git apply -p1` would then strip into the wrong file even though
        // the digest still matched the reviewed bytes.
        patch_args.extend([
            OsString::from("--src-prefix=a/"),
            OsString::from("--dst-prefix=b/"),
        ]);
        patch_args.extend(DIFF_SAFETY.iter().map(OsString::from));
        patch_args.extend([
            OsString::from("--ignore-submodules=all"),
            OsString::from(&base),
            OsString::from("--"),
        ]);
        let mut patch_bytes = git_bytes_output_with(
            &worktree.path,
            &sandbox,
            &lane_overrides,
            &os_refs(&patch_args),
        )?
        .stdout;
        let mut skipped_untracked = Vec::new();
        for file in &untracked {
            let path = worktree.path.join(file);
            let is_file = match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_file() => true,
                Ok(meta) if meta.file_type().is_symlink() => {
                    std::fs::metadata(&path).is_ok_and(|target| target.file_type().is_file())
                }
                _ => false,
            };
            if !is_file {
                skipped_untracked.push(file.to_string_lossy().into_owned());
                continue;
            }
            let mut file_stat_args = vec![
                OsString::from("diff"),
                OsString::from("--no-index"),
                OsString::from("--stat"),
            ];
            file_stat_args.extend(DIFF_SAFETY.iter().map(OsString::from));
            file_stat_args.extend([OsString::from("--"), OsString::from(NULL_DEV), file.clone()]);
            let file_stat = String::from_utf8_lossy(&git_no_index_diff_bytes_output(
                &worktree.path,
                &sandbox,
                &lane_overrides,
                &os_refs(&file_stat_args),
            )?)
            .into_owned();
            if !file_stat.is_empty() {
                stat.push_str(&file_stat);
                if !stat.ends_with('\n') {
                    stat.push('\n');
                }
            }
            let mut file_patch_args = vec![
                OsString::from("diff"),
                OsString::from("--no-index"),
                OsString::from("--binary"),
            ];
            file_patch_args.extend([
                OsString::from("--src-prefix=a/"),
                OsString::from("--dst-prefix=b/"),
            ]);
            file_patch_args.extend(DIFF_SAFETY.iter().map(OsString::from));
            file_patch_args.extend([OsString::from("--"), OsString::from(NULL_DEV), file.clone()]);
            let file_patch = git_no_index_diff_bytes_output(
                &worktree.path,
                &sandbox,
                &lane_overrides,
                &os_refs(&file_patch_args),
            )?;
            if !file_patch.is_empty() {
                if !patch_bytes.is_empty() && !patch_bytes.ends_with(b"\n") {
                    patch_bytes.push(b'\n');
                }
                patch_bytes.extend_from_slice(&file_patch);
                if !patch_bytes.ends_with(b"\n") {
                    patch_bytes.push(b'\n');
                }
            }
            changed_files.push(file.to_string_lossy().into_owned());
        }
        changed_files.sort();
        changed_files.dedup();
        skipped_untracked.sort();
        skipped_untracked.dedup();
        let digest = format!("sha256:{:x}", Sha256::digest(&patch_bytes));
        let patch = String::from_utf8_lossy(&patch_bytes).into_owned();
        let patch_base64 = STANDARD.encode(&patch_bytes);
        Ok(WorktreeDiff {
            name: worktree.name,
            path: worktree.path,
            branch: worktree.branch,
            base,
            dirty: inspection.dirty,
            staged: inspection.staged,
            unstaged: inspection.unstaged,
            untracked: inspection.untracked,
            changed_files,
            skipped_untracked,
            stat,
            patch,
            patch_bytes,
            patch_base64,
            patch_digest: digest,
        })
    }

    /// Apply a reviewed worktree patch to the repository root.
    ///
    /// Applying never commits, merges, or force-updates branches. It requires
    /// explicit approval bound to the digest of the patch the human reviewed,
    /// refuses patches that changed since review, and refuses patches that do
    /// not apply cleanly.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeApprovalRequired`] without explicit
    /// approval or without a reviewed patch digest,
    /// [`ToolsError::WorktreePatchChanged`] when the digest no longer matches,
    /// and [`ToolsError::Git`] for empty or conflicting patches.
    pub fn apply(
        &self,
        name: &str,
        approval: WorktreeApproval<'_>,
    ) -> Result<WorktreeApplication, ToolsError> {
        if !approval.approved || approval.patch_digest.is_none() {
            return Err(ToolsError::WorktreeApprovalRequired(name.to_string()));
        }
        let diff = self.diff(name)?;
        if approval.patch_digest != Some(diff.patch_digest.as_str()) {
            return Err(ToolsError::WorktreePatchChanged(name.to_string()));
        }
        if diff.patch_bytes.is_empty() {
            return Err(ToolsError::Git(format!(
                "worktree `{name}` has no changes to apply"
            )));
        }
        reject_unsafe_patch_entries(&diff.patch_bytes, name)?;
        let sandbox = self.sandbox();
        git_apply_sandboxed(&self.root, &sandbox, &diff.patch_bytes, true)?;
        git_apply_sandboxed(&self.root, &sandbox, &diff.patch_bytes, false)?;
        Ok(WorktreeApplication {
            name: diff.name,
            path: diff.path,
            branch: diff.branch,
            applied: true,
            changed_files: diff.changed_files,
        })
    }

    /// Inspect any listed worktree entry, including the main worktree.
    ///
    /// Missing paths are reported as stale and git failures as unreadable
    /// instead of failing the caller, so a listing stays complete.
    pub fn inspect_entry(&self, worktree: &Worktree) -> WorktreeInspection {
        self.inspect_entry_probe(worktree).0
    }

    /// [`Self::inspect_entry`] together with the overrides derived from the
    /// entry's own path, which the diff flow reuses for its own commands.
    /// `None` accompanies every inspection that could not reach a
    /// successful probe, so callers never mix a failed probe with
    /// lane-side commands.
    fn inspect_entry_probe(
        &self,
        worktree: &Worktree,
    ) -> (WorktreeInspection, Option<Vec<String>>) {
        // The stale check runs before the probe: a hand-deleted worktree has
        // no repository to probe, and its state is Stale, not Unreadable.
        if std::fs::symlink_metadata(&worktree.path)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            return (
                inspection_base(
                    worktree,
                    WorktreeState::Stale,
                    Some(format!(
                        "worktree path `{}` does not exist",
                        worktree.path.display()
                    )),
                ),
                None,
            );
        }
        // The probe reads this path's own configuration, so the overrides
        // describe the repository the path actually answers to, and a
        // configuration change between two calls is always seen.
        let overrides = match discover_repo_command_overrides(&worktree.path, &self.sandbox()) {
            Ok(overrides) => overrides,
            Err(error) => {
                return (
                    inspection_base(worktree, WorktreeState::Unreadable, Some(error.to_string())),
                    None,
                );
            }
        };
        (
            self.inspect_entry_with(worktree, &overrides),
            Some(overrides),
        )
    }

    /// Shared body of [`Self::inspect_entry_probe`]. `overrides` must come
    /// from a probe of the entry's own path: the commands here run inside
    /// it, and overrides from another repository would leave drivers that
    /// only the entry's configuration defines unneutralised.
    fn inspect_entry_with(&self, worktree: &Worktree, overrides: &[String]) -> WorktreeInspection {
        let base =
            |state: WorktreeState, error: Option<String>| inspection_base(worktree, state, error);
        if std::fs::symlink_metadata(&worktree.path)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            return base(
                WorktreeState::Stale,
                Some(format!(
                    "worktree path `{}` does not exist",
                    worktree.path.display()
                )),
            );
        }
        let status = match git_output_with(
            &worktree.path,
            &self.sandbox(),
            overrides,
            &[
                OsStr::new("status"),
                OsStr::new("--porcelain=v1"),
                OsStr::new("--untracked-files=all"),
                OsStr::new("--ignore-submodules=all"),
            ],
        ) {
            Ok(status) => status,
            Err(error) => {
                return base(WorktreeState::Unreadable, Some(error.to_string()));
            }
        };
        let mut staged = false;
        let mut unstaged = false;
        let mut untracked = false;
        let mut changed_files = Vec::new();
        for line in status.lines() {
            if line.len() < 4 {
                continue;
            }
            let bytes = line.as_bytes();
            let index_status = bytes[0] as char;
            let worktree_status = bytes[1] as char;
            if index_status == '?' && worktree_status == '?' {
                untracked = true;
            } else {
                if index_status != ' ' {
                    staged = true;
                }
                if worktree_status != ' ' {
                    unstaged = true;
                }
            }
            let path = line.get(3..).unwrap_or("").to_string();
            if !path.is_empty() {
                changed_files.push(path);
            }
        }
        // Listed entries already carry the commit `HEAD` resolved to, from
        // the same porcelain enumeration; only an entry built outside the
        // listing needs a read of its own.
        let head = if worktree.head.is_empty() {
            git_output_with(
                &worktree.path,
                &self.sandbox(),
                overrides,
                &[
                    OsStr::new("rev-parse"),
                    OsStr::new("--short"),
                    OsStr::new("HEAD"),
                ],
            )
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
        } else {
            short_commit_prefix(&worktree.head)
        };
        let state = if worktree.detached {
            WorktreeState::Detached
        } else {
            WorktreeState::Ready
        };
        WorktreeInspection {
            name: worktree.name.clone(),
            path: worktree.path.clone(),
            branch: worktree.branch.clone(),
            detached: worktree.detached,
            state,
            error: None,
            dirty: staged || unstaged || untracked,
            staged,
            unstaged,
            untracked,
            changed_files,
            head,
        }
    }

    fn find_managed(&self, name: &str) -> Result<Worktree, ToolsError> {
        self.find_managed_with(name, &self.discover_overrides()?)
    }

    fn find_managed_with(&self, name: &str, overrides: &[String]) -> Result<Worktree, ToolsError> {
        validate_name(name)?;
        let expected_path = canonical_worktree_path(&self.base_dir.join(name))?;
        let expected_branch = format!("fcode/{name}");
        self.list_with(overrides)?
            .into_iter()
            .find(|worktree| {
                worktree.path == expected_path
                    && (worktree.branch == expected_branch
                        || (worktree.detached && worktree.branch.is_empty()))
            })
            .ok_or_else(|| ToolsError::WorktreeNotFound(name.to_string()))
    }

    fn base_commit_with(
        &self,
        worktree: &Worktree,
        overrides: &[String],
        lane_overrides: &[String],
    ) -> Result<String, ToolsError> {
        let sandbox = self.sandbox();
        let root_head = git_output_with(
            &self.root,
            &sandbox,
            overrides,
            &[OsStr::new("rev-parse"), OsStr::new("HEAD")],
        )?
        .trim()
        .to_string();
        let worktree_head = git_output_with(
            &worktree.path,
            &sandbox,
            lane_overrides,
            &[OsStr::new("rev-parse"), OsStr::new("HEAD")],
        )?
        .trim()
        .to_string();
        let output = git_command_with(&self.root, &sandbox, overrides)?
            .args(["merge-base", &root_head, &worktree_head])
            .output()?;
        if output.status.success() {
            let merged = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !merged.is_empty() {
                return Ok(merged);
            }
        }
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(ToolsError::Git(if detail.is_empty() {
            format!("no merge base between root HEAD {root_head} and worktree HEAD {worktree_head}")
        } else {
            format!(
                "no merge base between root HEAD {root_head} and worktree HEAD {worktree_head}: {detail}"
            )
        }))
    }

    /// Remove a managed worktree and delete its `fcode/<name>` branch.
    ///
    /// Only worktrees created by this manager are eligible: the path must be
    /// exactly `<base_dir>/<name>` and the branch must be exactly
    /// `fcode/<name>`. The main worktree, a nested repository, or a worktree
    /// that merely shares a basename is never removed.
    ///
    /// The branch is deleted with `git branch -d` so unmerged commits stop the
    /// deletion; `force` opts into `git branch -D` and `worktree remove
    /// --force`.
    ///
    /// A detached `HEAD` that is contained in no branch or tag is reachable
    /// only through this worktree, so removing it without `force` is refused:
    /// garbage collection would drop those commits.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeNotFound`] for unmanaged entries and
    /// [`ToolsError::Git`] when removal or branch deletion fails.
    pub fn remove(&self, name: &str, force: bool) -> Result<(), ToolsError> {
        let worktree = self.find_managed(name)?;
        let inspection = self.inspect_entry(&worktree);
        match inspection.state {
            WorktreeState::Stale => {}
            WorktreeState::Unreadable if !force => {
                return Err(ToolsError::WorktreeUnreadable(name.to_string()));
            }
            _ if inspection.dirty && !force => {
                return Err(ToolsError::WorktreeDirty(
                    name.to_string(),
                    inspection.changed_files.join(", "),
                ));
            }
            _ => {}
        }
        // Gitignored local files are invisible to the dirty check above, and
        // `git worktree remove` without `--force` deletes them silently even
        // though no commit ever contained them. Requiring force for them is
        // what makes "removal guards uncommitted work" true in full.
        if !force && inspection.state != WorktreeState::Stale {
            let ignored = self.ignored_paths_at(&worktree.path)?;
            if !ignored.is_empty() {
                let mut listed = ignored
                    .iter()
                    .take(8)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                if ignored.len() > 8 {
                    listed.push_str(&format!(", +{} more", ignored.len() - 8));
                }
                return Err(ToolsError::WorktreeIgnored(name.to_string(), listed));
            }
        }
        if inspection.state == WorktreeState::Detached
            && !force
            && let Some(head) = self.unreachable_detached_head(&worktree)?
        {
            return Err(ToolsError::WorktreeDetachedUnreachable(
                name.to_string(),
                head,
            ));
        }
        remove_daemon_scratch_links(&worktree.path)?;
        let branch = if worktree.branch.is_empty() {
            format!("fcode/{name}")
        } else {
            worktree.branch.clone()
        };
        let mut command = git_command(&self.root, &self.sandbox())?;
        command.args(["worktree", "remove"]);
        if force || inspection.state == WorktreeState::Stale {
            command.arg("--force");
        }
        let output = command.arg(&worktree.path).output()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            match inspection.state {
                WorktreeState::Stale => {
                    // The worktree entry may already have been pruned while the
                    // branch survived; prune removes any remaining stale entry.
                    let prune = git_command(&self.root, &self.sandbox())?
                        .args(["worktree", "prune"])
                        .output()?;
                    if !prune.status.success() {
                        return Err(ToolsError::Git(format!(
                            "failed to remove stale worktree `{name}`: {stderr}; prune failed: {}",
                            String::from_utf8_lossy(&prune.stderr).trim()
                        )));
                    }
                }
                WorktreeState::Unreadable if force => {
                    remove_path_force(&worktree.path)?;
                    let prune = git_command(&self.root, &self.sandbox())?
                        .args(["worktree", "prune"])
                        .output()?;
                    if !prune.status.success() {
                        return Err(ToolsError::Git(format!(
                            "removed unreadable worktree `{name}` path but git worktree prune failed: {}",
                            String::from_utf8_lossy(&prune.stderr).trim()
                        )));
                    }
                }
                _ => return Err(ToolsError::Git(stderr)),
            }
        }
        if self.branch_exists(&branch)? {
            let output = git_command(&self.root, &self.sandbox())?
                .args(["branch", if force { "-D" } else { "-d" }, &branch])
                .output()?;
            if !output.status.success() {
                return Err(ToolsError::Git(format!(
                    "worktree removed but branch `{branch}` was kept: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
        Ok(())
    }

    /// Gitignored paths inside a managed worktree: the local files that
    /// `git status` hides and that an unforced `git worktree remove` would
    /// delete without a trace.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeNotFound`] when the name is not managed
    /// and [`ToolsError::Git`] when the status probe fails.
    pub fn ignored_paths(&self, name: &str) -> Result<Vec<String>, ToolsError> {
        let worktree = self.find_managed(name)?;
        self.ignored_paths_at(&worktree.path)
    }

    fn ignored_paths_at(&self, path: &Path) -> Result<Vec<String>, ToolsError> {
        let output = git_output(
            path,
            &self.sandbox(),
            &[
                OsStr::new("status"),
                OsStr::new("--porcelain=v1"),
                OsStr::new("--ignored=matching"),
                OsStr::new("--untracked-files=all"),
                OsStr::new("--ignore-submodules=all"),
            ],
        )?;
        Ok(output
            .lines()
            .filter_map(|line| line.strip_prefix("!! "))
            .map(|path| path.trim_matches('"').to_string())
            .filter(|path| {
                let trimmed = path.trim_end_matches('/');
                trimmed != fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME
                    && !trimmed.starts_with(&format!(
                        "{}/",
                        fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME
                    ))
            })
            .collect())
    }

    /// Detached `HEAD` commit id when it is contained in no branch or tag.
    ///
    /// Such a commit is reachable only through this worktree's `HEAD`, so
    /// removing the worktree would let garbage collection drop it. A `HEAD`
    /// git cannot evaluate is treated as unreachable as well: the safe
    /// direction is always to require `force`.
    fn unreachable_detached_head(&self, worktree: &Worktree) -> Result<Option<String>, ToolsError> {
        let Ok(head) = git_output(
            &worktree.path,
            &self.sandbox(),
            &[OsStr::new("rev-parse"), OsStr::new("HEAD")],
        ) else {
            return Ok(Some("unresolvable HEAD".to_string()));
        };
        let head = head.trim().to_string();
        if head.is_empty() {
            return Ok(Some("unresolvable HEAD".to_string()));
        }
        let output = git_command(&worktree.path, &self.sandbox())?
            .args([
                "for-each-ref",
                &format!("--contains={head}"),
                "--format=%(refname)",
                "refs/heads",
                "refs/tags",
            ])
            .output()?;
        if !output.status.success() {
            return Ok(Some(head));
        }
        let contained = String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|line| !line.trim().is_empty());
        Ok(if contained { None } else { Some(head) })
    }

    /// Current commit id of a local branch, for rollback safety checks.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::Git`] when the branch cannot be resolved.
    pub fn branch_tip(&self, branch: &str) -> Result<String, ToolsError> {
        let output = git_command(&self.root, &self.sandbox())?
            .args(["rev-parse", "--verify", &format!("refs/heads/{branch}")])
            .output()?;
        if !output.status.success() {
            return Err(ToolsError::Git(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    /// Delete a worktree branch only when its tip still equals `expected_tip`.
    ///
    /// This is for rolling back a just-created branch that has not received
    /// any commits since creation. A branch whose tip advanced is left intact.
    /// The check and the delete are one atomic `update-ref` operation: git
    /// removes the ref only if its stored value still matches, so a concurrent
    /// process that advances the branch after this call started cannot have
    /// its commit deleted.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::Git`] when git rejects the deletion.
    pub fn delete_branch_if_unchanged(
        &self,
        branch: &str,
        expected_tip: &str,
    ) -> Result<bool, ToolsError> {
        if expected_tip.is_empty() {
            return Ok(false);
        }
        let output = git_command(&self.root, &self.sandbox())?
            .args([
                "update-ref",
                "-d",
                "--no-deref",
                &format!("refs/heads/{branch}"),
                expected_tip,
            ])
            .output()?;
        if output.status.success() {
            return Ok(true);
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.contains("is at") && stderr.contains("but expected") {
            // The ref moved between the caller's tip read and this delete;
            // the whole point of the compare-and-delete is to leave it alone.
            return Ok(false);
        }
        Err(ToolsError::Git(stderr))
    }

    fn branch_exists(&self, branch: &str) -> Result<bool, ToolsError> {
        let output = git_command(&self.root, &self.sandbox())?
            .args([
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ])
            .output()?;
        Ok(output.status.success())
    }
}

fn remove_daemon_scratch_links(worktree_path: &Path) -> Result<(), ToolsError> {
    let scratch = worktree_path.join(fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME);
    let Some(scratch_meta) = (match std::fs::symlink_metadata(&scratch) {
        Ok(meta) => Some(meta),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(ToolsError::Io(err)),
    }) else {
        return Ok(());
    };
    if scratch_meta.file_type().is_symlink() || !scratch_meta.file_type().is_dir() {
        return Ok(());
    }

    let cargo_home = scratch.join("cargo-home");
    let cargo_home_meta = match std::fs::symlink_metadata(&cargo_home) {
        Ok(meta) => Some(meta),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(ToolsError::Io(err)),
    };
    if let Some(meta) = cargo_home_meta
        && !meta.file_type().is_symlink()
        && meta.file_type().is_dir()
    {
        for name in ["registry", "bin"] {
            remove_symlink_or_junction_if_present(&cargo_home.join(name))?;
        }

        let git = cargo_home.join("git");
        let git_meta = match std::fs::symlink_metadata(&git) {
            Ok(meta) => Some(meta),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(ToolsError::Io(err)),
        };
        if let Some(meta) = git_meta
            && !meta.file_type().is_symlink()
            && meta.file_type().is_dir()
        {
            for name in ["db", "checkouts"] {
                remove_symlink_or_junction_if_present(&git.join(name))?;
            }
        }
    }

    Ok(())
}

fn remove_symlink_or_junction_if_present(path: &Path) -> Result<(), ToolsError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(ToolsError::Io(err)),
    };
    if !meta.file_type().is_symlink() {
        return Ok(());
    }

    #[cfg(windows)]
    std::fs::remove_dir(path)?;
    #[cfg(not(windows))]
    std::fs::remove_file(path)?;
    Ok(())
}

fn os_refs(args: &[OsString]) -> Vec<&OsStr> {
    args.iter().map(OsString::as_os_str).collect()
}

#[cfg(unix)]
fn os_string_from_bytes(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(bytes.to_vec())
}

#[cfg(not(unix))]
fn os_string_from_bytes(bytes: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

fn sandbox_helper() -> Option<PathBuf> {
    // Shared with the daemon's shell path and the `fcode-sandbox` helper
    // binary: the small helper is preferred, the daemon is the fallback.
    fcode_winjob::sandbox_spec::resolve_sandbox_helper()
}

const STATIC_GIT_CONFIG: &[(&str, &str)] = &[
    ("core.fsmonitor", "false"),
    ("core.pager", "cat"),
    ("core.editor", "true"),
    ("sequence.editor", "true"),
    ("core.sshCommand", "false"),
    ("core.askPass", "false"),
    ("credential.helper", ""),
    ("credential.interactive", "false"),
    ("gpg.program", "false"),
    ("gpg.openpgp.program", "false"),
    ("gpg.x509.program", "false"),
    ("gpg.ssh.program", "false"),
    ("commit.gpgsign", "false"),
    ("tag.gpgsign", "false"),
    ("diff.external", "false"),
    ("submodule.recurse", "false"),
    ("fetch.recurseSubmodules", "false"),
    ("diff.ignoreSubmodules", "all"),
    ("status.submoduleSummary", "false"),
    ("protocol.allow", "never"),
];

fn apply_managed_git_environment(command: &mut Command) {
    // Start from an empty environment. Skipping a variable in the copy loop
    // below does not remove it from the environment the child inherits, so a
    // `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE` or `GIT_CONFIG_PARAMETERS`
    // that the daemon process happens to carry would otherwise survive into a
    // managed call and point git at another repository or index despite `-C`.
    // Clearing first lets the copy re-add only the safe platform variables and
    // the managed overrides, and the managed override block then pins the rest.
    command.env_clear();
    for (key, value) in std::env::vars_os() {
        let upper = key.to_string_lossy().to_ascii_uppercase();
        if upper.starts_with("GIT_")
            || matches!(
                upper.as_str(),
                "SSH_AUTH_SOCK" | "SSH_ASKPASS" | "EDITOR" | "VISUAL" | "PAGER"
            )
        {
            continue;
        }
        command.env(key, value);
    }
    command
        .env("GIT_CONFIG_GLOBAL", NULL_DEV)
        .env("GIT_CONFIG_SYSTEM", NULL_DEV)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_ATTR_GLOBAL", NULL_DEV)
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .env("GIT_EDITOR", "true")
        .env("EDITOR", "true")
        .env("VISUAL", "true")
        .env("GIT_SEQUENCE_EDITOR", "true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "false")
        .env("SSH_ASKPASS", "false")
        .env("GIT_SSH_COMMAND", "false")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0");
}

fn add_managed_git_arguments(
    command: &mut Command,
    sandbox: &GitSandbox,
    cwd: &Path,
    dynamic_overrides: &[String],
) {
    add_managed_git_arguments_with(
        command,
        sandbox,
        cwd,
        dynamic_overrides,
        current_user_owns(cwd),
    );
}

/// Whether the operator's own git accepts `cwd` on ownership alone: git
/// accepts a directory owned by the caller and rejects everything else
/// unless the operator listed it in `safe.directory` (those entries are
/// passed separately from `sandbox.safe_directories`). A managed call under
/// the AppContainer token cannot tell ownership from its own token, so only
/// this check, made outside the sandbox, decides whether the invocation
/// directory may be re-added as `safe.directory`. A directory the operator
/// does not own and has not verified stays unusable, failing closed.
fn current_user_owns(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        use std::sync::OnceLock;
        // The crate forbids `unsafe`, so the current uid is learned the same
        // way git will apply it: a file created by this process is owned by
        // this process's uid. Creation failure yields no oracle, and no
        // oracle means no invocation directory is ever trusted.
        static SELF_UID: OnceLock<Option<u32>> = OnceLock::new();
        let self_uid = *SELF_UID.get_or_init(|| {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_nanos();
            let probe = std::env::temp_dir()
                .join(format!("fcode-self-owner-{}-{nonce:x}", std::process::id()));
            let uid = std::fs::File::create_new(&probe)
                .and_then(|_| std::fs::metadata(&probe))
                .ok()
                .map(|meta| meta.uid());
            let _ = std::fs::remove_file(&probe);
            uid
        });
        match self_uid {
            Some(uid) => std::fs::metadata(path).is_ok_and(|meta| meta.uid() == uid),
            None => false,
        }
    }
    #[cfg(not(unix))]
    {
        fcode_winjob::appcontainer::path_owner_is_current_user(path).unwrap_or(false)
    }
}

fn add_managed_git_arguments_with(
    command: &mut Command,
    sandbox: &GitSandbox,
    cwd: &Path,
    dynamic_overrides: &[String],
    trust_invocation_directory: bool,
) {
    command.arg("--no-pager");
    // Managed git ignores the user's global/system configuration, so a folder
    // the operator owns (git's own ownership rule accepts it) or trusted via
    // `safe.directory` would look like "dubious ownership" to a managed call
    // running under a different token. Re-add exactly those paths: the
    // operator's verified entries always, and the invocation directory only
    // while the current user owns it. A repository the operator has not
    // trusted (not owned, not verified) therefore fails closed instead of
    // being silently usable. `*` is never passed, so git's ownership check
    // always remains in force.
    let mut safe_directories = sandbox.safe_directories.clone();
    if trust_invocation_directory {
        push_safe_directory(&mut safe_directories, canonical_safe_directory(cwd));
    }
    for directory in safe_directories {
        command.args(["-c", &format!("safe.directory={directory}")]);
    }
    command.args(["-c", &format!("core.hooksPath={NULL_DEV}")]);
    command.args(["-c", &format!("core.attributesFile={NULL_DEV}")]);
    for (key, value) in STATIC_GIT_CONFIG {
        command.args(["-c", &format!("{key}={value}")]);
    }
    for override_value in dynamic_overrides {
        command.args(["-c", override_value]);
    }
}

fn push_safe_directory(list: &mut Vec<String>, candidate: String) {
    if !candidate.is_empty() && !list.iter().any(|existing| existing == &candidate) {
        list.push(candidate);
    }
}

/// Canonical text for a `safe.directory` value. On Windows this drops the
/// extended-length prefix so the value matches what git compares against.
fn canonical_safe_directory(path: &Path) -> String {
    canonical_worktree_path(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Whether the operator's own, non-sandboxed git already runs cleanly in `cwd`.
/// A managed call runs git under the sandbox with the user configuration
/// dropped, so it can only be granted a `safe.directory` for a repository the
/// operator's own git (which reads their real global/system config) already
/// accepts. A repository the operator has not trusted (dubious ownership)
/// returns false and stays unusable, failing closed.
fn own_git_accepts(cwd: &Path) -> bool {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--git-dir"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1");
    scrub_repository_redirect_vars(&mut command);
    command.output().is_ok_and(|output| output.status.success())
}

/// The operator's `safe.directory` values, read from their own global and
/// system configuration only (never the repository), with the wildcard `*`
/// dropped so the ownership check is never fully disabled.
fn operator_safe_directories() -> Vec<String> {
    let mut values = Vec::new();
    for scope in ["--global", "--system"] {
        let mut command = Command::new("git");
        command
            .args(["config", scope, "--get-all", "safe.directory"])
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .env("GIT_OPTIONAL_LOCKS", "0");
        scrub_repository_redirect_vars(&mut command);
        if let Ok(output) = command.output()
            && output.status.success()
        {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let value = line.trim();
                if value.is_empty() || value == "*" {
                    continue;
                }
                push_safe_directory(&mut values, value.to_string());
            }
        }
    }
    values
}

/// Remove inherited variables that would point git at another repository or
/// index, so an operator-owned read runs against the intended targets.
fn scrub_repository_redirect_vars(command: &mut Command) {
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_CONFIG_PARAMETERS",
        "GIT_SSH_COMMAND",
        "GIT_PROXY_COMMAND",
    ] {
        command.env_remove(key);
    }
}

fn build_managed_git_command(
    cwd: &Path,
    sandbox: &GitSandbox,
    dynamic_overrides: &[String],
    use_sandbox: bool,
) -> Result<Command, ToolsError> {
    let mut command = if use_sandbox && let Some(helper) = &sandbox.helper {
        let mut command = Command::new(helper);
        command.args(["sandbox-exec", "--no-network"]);
        for extra in &sandbox.extra_writable {
            command.arg("--rw").arg(extra);
        }
        command.arg(&sandbox.workspace).arg("--").arg("git");
        command
    } else {
        Command::new("git")
    };
    add_managed_git_arguments(&mut command, sandbox, cwd, dynamic_overrides);
    command.arg("-C").arg(cwd);
    apply_managed_git_environment(&mut command);
    command.current_dir(&sandbox.workspace);
    Ok(command)
}

fn config_key_section_var<'a>(key: &'a str, section: &str) -> Option<(&'a str, &'a str)> {
    if key.len() <= section.len()
        || !key.is_char_boundary(section.len())
        || !key[..section.len()].eq_ignore_ascii_case(section)
        || key.as_bytes().get(section.len()) != Some(&b'.')
    {
        return None;
    }
    let rest = &key[section.len() + 1..];
    let (name, var) = rest.rsplit_once('.')?;
    if name.is_empty() || var.is_empty() {
        return None;
    }
    Some((name, var))
}

fn discover_repo_command_overrides(
    cwd: &Path,
    sandbox: &GitSandbox,
) -> Result<Vec<String>, ToolsError> {
    let mut command = build_managed_git_command(cwd, sandbox, &[], false)?;
    command
        .args(["config", "--list", "--name-only", "-z"])
        .stdin(Stdio::null());
    let output = command.output()?;
    if !output.status.success() {
        return Err(ToolsError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let mut filter_names = std::collections::BTreeSet::new();
    let mut merge_names = std::collections::BTreeSet::new();
    let mut overrides = std::collections::BTreeSet::new();
    for key in output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|bytes| !bytes.is_empty())
    {
        let key = String::from_utf8_lossy(key);
        if let Some((name, var)) = config_key_section_var(&key, "filter")
            && matches!(
                var.to_ascii_lowercase().as_str(),
                "clean" | "smudge" | "process" | "required"
            )
        {
            filter_names.insert(name.to_string());
        }
        if let Some((name, var)) = config_key_section_var(&key, "merge")
            && var.eq_ignore_ascii_case("driver")
            && !name.is_empty()
        {
            merge_names.insert(name.to_string());
        }
        if let Some((_, var)) = config_key_section_var(&key, "diff")
            && matches!(var.to_ascii_lowercase().as_str(), "command" | "textconv")
        {
            overrides.insert(format!("{key}="));
        }
        if let Some((_, var)) = config_key_section_var(&key, "credential")
            && var.eq_ignore_ascii_case("helper")
        {
            overrides.insert(format!("{key}="));
        }
        if let Some((_, var)) = config_key_section_var(&key, "submodule")
            && var.eq_ignore_ascii_case("update")
        {
            overrides.insert(format!("{key}=none"));
        }
        if let Some((name, _)) = config_key_section_var(&key, "alias")
            && !name.is_empty()
        {
            overrides.insert(format!("{key}="));
        }
        if let Some((name, var)) = config_key_section_var(&key, "gpg")
            && var.eq_ignore_ascii_case("program")
            && !name.is_empty()
        {
            overrides.insert(format!("{key}=false"));
        }
    }
    for name in filter_names {
        for var in ["clean", "smudge", "process"] {
            overrides.insert(format!("filter.{name}.{var}="));
        }
        overrides.insert(format!("filter.{name}.required=false"));
    }
    for name in merge_names {
        overrides.insert(format!("merge.{name}.driver=false"));
    }
    Ok(overrides.into_iter().collect())
}

fn git_command(cwd: &Path, sandbox: &GitSandbox) -> Result<Command, ToolsError> {
    if sandbox.helper.is_none() {
        // `git_command_with` re-derives the overrides in helper-less mode.
        return git_command_with(cwd, sandbox, &[]);
    }
    let overrides = discover_repo_command_overrides(cwd, sandbox)?;
    git_command_with(cwd, sandbox, &overrides)
}

/// Build a managed git command from overrides the caller already probed, so a
/// multi-call operation reads the repository configuration once (see
/// [`WorktreeManager::list_inspected`]).
///
/// The shared probe describes the configuration as it was when the probe ran.
/// That is only acceptable while a sandbox helper contains whatever the
/// repository configures: without a helper the command executes as plain
/// unsandboxed git, and a driver the repository gained after the probe would
/// run with daemon rights despite a stale override list. In helper-less mode
/// the overrides are therefore re-derived from the configuration the executed
/// call will actually read.
fn git_command_with(
    cwd: &Path,
    sandbox: &GitSandbox,
    overrides: &[String],
) -> Result<Command, ToolsError> {
    let fresh;
    let overrides = if sandbox.helper.is_none() {
        fresh = discover_repo_command_overrides(cwd, sandbox)?;
        &fresh
    } else {
        overrides
    };
    build_managed_git_command(cwd, sandbox, overrides, true)
}

fn short_commit_prefix(commit: &str) -> String {
    commit.chars().take(7).collect()
}

/// Neutral inspection shell for a listed entry whose state is known without
/// reading the worktree (missing path, failed probe).
fn inspection_base(
    worktree: &Worktree,
    state: WorktreeState,
    error: Option<String>,
) -> WorktreeInspection {
    WorktreeInspection {
        name: worktree.name.clone(),
        path: worktree.path.clone(),
        branch: worktree.branch.clone(),
        detached: worktree.detached,
        state,
        error,
        dirty: false,
        staged: false,
        unstaged: false,
        untracked: false,
        changed_files: Vec::new(),
        head: String::new(),
    }
}

/// Forward the sandbox launcher's slow-launch reports. The managed
/// spawn captures the helper's stderr, which would otherwise throw the
/// phase timings away with a successful call.
fn surface_sandbox_diagnostics(stderr: &[u8]) {
    for line in String::from_utf8_lossy(stderr)
        .lines()
        .filter(|line| line.starts_with("fcode-winjob:"))
    {
        eprintln!("{line}");
    }
}

fn git_bytes_output_with(
    cwd: &Path,
    sandbox: &GitSandbox,
    overrides: &[String],
    args: &[&OsStr],
) -> Result<Output, ToolsError> {
    let output = git_command_with(cwd, sandbox, overrides)?
        .args(args)
        .output()?;
    surface_sandbox_diagnostics(&output.stderr);
    if !output.status.success() {
        return Err(ToolsError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(output)
}

fn git_output(cwd: &Path, sandbox: &GitSandbox, args: &[&OsStr]) -> Result<String, ToolsError> {
    if sandbox.helper.is_none() {
        return git_output_with(cwd, sandbox, &[], args);
    }
    let overrides = discover_repo_command_overrides(cwd, sandbox)?;
    git_output_with(cwd, sandbox, &overrides, args)
}

fn git_output_with(
    cwd: &Path,
    sandbox: &GitSandbox,
    overrides: &[String],
    args: &[&OsStr],
) -> Result<String, ToolsError> {
    Ok(
        String::from_utf8_lossy(&git_bytes_output_with(cwd, sandbox, overrides, args)?.stdout)
            .into_owned(),
    )
}

/// `git diff --no-index` returns status 1 for differences, but also for access
/// errors; an empty stdout with status 1 means git failed to read the file.
fn git_no_index_diff_bytes_output(
    cwd: &Path,
    sandbox: &GitSandbox,
    overrides: &[String],
    args: &[&OsStr],
) -> Result<Vec<u8>, ToolsError> {
    let output = git_command_with(cwd, sandbox, overrides)?
        .args(args)
        .output()?;
    surface_sandbox_diagnostics(&output.stderr);
    if !output.status.success() && (output.status.code() != Some(1) || output.stdout.is_empty()) {
        return Err(ToolsError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(output.stdout)
}

#[cfg(unix)]
fn os_string_bytes(value: &OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    value.as_bytes().to_vec()
}

#[cfg(not(unix))]
fn os_string_bytes(value: &OsStr) -> Vec<u8> {
    value.to_string_lossy().as_bytes().to_vec()
}

/// Spawn `command` and feed `input` to its stdin on a helper thread while this
/// thread drains stdout/stderr. Writing all input first and only then waiting
/// would deadlock once git fills the output pipe: git blocks writing its
/// results, this process blocks writing input, and neither side drains the
/// other. Used by the attribute probe and patch application, which can carry
/// many paths or a large patch.
fn run_git_with_stdin(mut command: Command, input: &[u8]) -> Result<Output, ToolsError> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| ToolsError::Git("failed to open git stdin".to_string()))?;
    let input = input.to_vec();
    let writer = std::thread::spawn(move || -> std::io::Result<()> {
        let result = stdin.write_all(&input);
        drop(stdin);
        result
    });
    let output = child.wait_with_output()?;
    writer
        .join()
        .map_err(|_| ToolsError::Git("git input writer panicked".to_string()))??;
    Ok(output)
}

/// A newly added or changed submodule gitlink (mode 160000) is hidden by the
/// `--ignore-submodules=all` used for patch generation, so `git apply` would
/// silently omit it while ordinary files still applied: the reviewed patch
/// would not be the patch actually applied. Detect a gitlink whose pointer
/// changes (or that is added or deleted) by entry mode and refuse the patch
/// instead of shipping an incomplete one.
fn reject_gitlink_changes(
    cwd: &Path,
    sandbox: &GitSandbox,
    overrides: &[String],
    base: &str,
    name: &str,
) -> Result<(), ToolsError> {
    for staged in [false, true] {
        // The managed defaults set `diff.ignoreSubmodules=all`, which also hides
        // gitlink pointer changes from `--raw`. Re-enable submodule visibility
        // for this mode-detection probe only: a later `-c` (added here, after
        // `-C`) overrides the earlier static one, and `-c` is a global option
        // so it must precede the `diff` subcommand.
        let mut args: Vec<&OsStr> = vec![
            OsStr::new("-c"),
            OsStr::new("diff.ignoreSubmodules=none"),
            OsStr::new("diff"),
            OsStr::new("--raw"),
            OsStr::new("-z"),
        ];
        if staged {
            args.push(OsStr::new("--cached"));
        }
        args.push(OsStr::new(base));
        // `--raw` reports entry modes without recursing into submodules and
        // without running any external diff or textconv driver, so this probe
        // stays inside the managed git guarantees.
        let raw = git_bytes_output_with(cwd, sandbox, overrides, &args)?;
        for record in raw
            .stdout
            .split(|byte| *byte == 0)
            .filter(|record| record.starts_with(b":"))
        {
            let header = String::from_utf8_lossy(record);
            let Some(header) = header.strip_prefix(':') else {
                continue;
            };
            let mut fields = header.split(' ');
            let old_mode = fields.next().unwrap_or("");
            let new_mode = fields.next().unwrap_or("");
            let old_sha = fields.next().unwrap_or("");
            let new_sha = fields.next().unwrap_or("");
            let touches_gitlink = old_mode == "160000" || new_mode == "160000";
            if touches_gitlink && old_sha != new_sha {
                return Err(ToolsError::Git(format!(
                    "refusing worktree `{name}` patch: a submodule (gitlink) pointer changed; managed worktree patches do not support submodules"
                )));
            }
        }
    }
    Ok(())
}

fn reject_filtered_paths(
    cwd: &Path,
    sandbox: &GitSandbox,
    overrides: &[String],
    paths: &[&OsStr],
    name: &str,
) -> Result<(), ToolsError> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut command = git_command_with(cwd, sandbox, overrides)?;
    command.args(["check-attr", "-z", "--stdin", "filter"]);
    let mut input = Vec::new();
    for path in paths {
        input.extend(os_string_bytes(path));
        input.push(0);
    }
    let output = run_git_with_stdin(command, &input)?;
    if !output.status.success() {
        return Err(ToolsError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let fields: Vec<&[u8]> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .collect();
    let (chunks, _) = fields.as_chunks::<3>();
    for [path, _, value] in chunks {
        let value = String::from_utf8_lossy(value);
        if value != "unspecified" && value != "unset" {
            let path = String::from_utf8_lossy(path);
            return Err(ToolsError::Git(format!(
                "refusing worktree `{name}` patch: `{path}` requires git filter `{value}`; managed worktree patches require unfiltered files (for example Git LFS is not supported)"
            )));
        }
    }
    Ok(())
}

fn git_apply_sandboxed(
    root: &Path,
    sandbox: &GitSandbox,
    patch: &[u8],
    check_only: bool,
) -> Result<(), ToolsError> {
    let mut command = git_command(root, sandbox)?;
    // `--whitespace=nowarn` disables the `apply.whitespace` configuration so
    // git applies exactly the reviewed bytes instead of "fixing" whitespace.
    command.args(["apply", "--whitespace=nowarn"]);
    if check_only {
        command.arg("--check");
    }
    command.arg("-");
    let output = run_git_with_stdin(command, patch)?;
    if !output.status.success() {
        return Err(ToolsError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
fn git_apply(root: &Path, patch: &[u8], check_only: bool) -> Result<(), ToolsError> {
    let sandbox = GitSandbox {
        workspace: root.to_path_buf(),
        extra_writable: Vec::new(),
        safe_directories: Vec::new(),
        helper: sandbox_helper(),
    };
    git_apply_sandboxed(root, &sandbox, patch, check_only)
}

fn reject_unsafe_patch_entries(patch: &[u8], name: &str) -> Result<(), ToolsError> {
    for line in patch.split(|byte| *byte == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if let Some(mode) = line.strip_prefix(b"new file mode ") {
            let mode = String::from_utf8_lossy(mode);
            let mode = mode.trim();
            if mode == "120000" || mode == "160000" {
                return Err(ToolsError::Git(format!(
                    "refusing worktree `{name}` patch: new file mode {mode} creates a symlink or submodule"
                )));
            }
        }
    }
    Ok(())
}

fn remove_path_force(path: &Path) -> Result<(), ToolsError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() && !meta.file_type().is_symlink() => {
            std::fs::remove_dir_all(path)?;
        }
        Ok(_) => std::fs::remove_file(path)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn canonical_worktree_path(path: &Path) -> Result<PathBuf, ToolsError> {
    let resolved = crate::policy::resolve_path(path)?;
    #[cfg(windows)]
    {
        let text = resolved.to_string_lossy();
        if let Some(stripped) = text.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(stripped));
        }
    }
    Ok(resolved)
}

fn validate_revision(revision: &str) -> Result<(), ToolsError> {
    let valid = !revision.is_empty()
        && revision.len() <= 128
        && !revision.starts_with('-')
        && !revision.contains("..")
        && !revision.chars().any(char::is_whitespace)
        && revision.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'/' | b'~' | b'^')
        });
    if valid {
        Ok(())
    } else {
        Err(ToolsError::InvalidRevision(revision.to_string()))
    }
}

fn validate_name(name: &str) -> Result<(), ToolsError> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(ToolsError::InvalidWorktreeName(name.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_AUTHOR_NAME", "fcode")
            .env("GIT_AUTHOR_EMAIL", "fcode@example.test")
            .env("GIT_COMMITTER_NAME", "fcode")
            .env("GIT_COMMITTER_EMAIL", "fcode@example.test")
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn repo_at(path: &Path) {
        git(path, &["init", "-q"]);
        std::fs::write(path.join("README.md"), "hello\n").expect("file");
        git(path, &["add", "."]);
        git(path, &["commit", "-q", "-m", "initial"]);
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("main-repo");
        std::fs::create_dir(&root).expect("repo dir");
        repo_at(&root);
        dir
    }

    fn bare_sandbox(root: &Path) -> GitSandbox {
        GitSandbox {
            workspace: root.to_path_buf(),
            extra_writable: Vec::new(),
            safe_directories: Vec::new(),
            helper: None,
        }
    }

    fn safe_directory_args(command: &std::process::Command) -> Vec<String> {
        command
            .get_args()
            .filter_map(|arg| {
                let arg = arg.to_string_lossy().into_owned();
                arg.starts_with("safe.directory=").then_some(arg)
            })
            .collect()
    }

    #[test]
    fn managed_git_arguments_trust_only_owned_invocation_directories() {
        let root = tempfile::tempdir().expect("root");
        let sandbox = bare_sandbox(root.path());
        let trusted = root.path().join("lane");
        std::fs::create_dir(&trusted).expect("lane");
        assert!(current_user_owns(&trusted));
        let mut command = std::process::Command::new("git");
        add_managed_git_arguments(&mut command, &sandbox, &trusted, &[]);
        let expected = format!("safe.directory={}", canonical_safe_directory(&trusted));
        assert!(
            safe_directory_args(&command).contains(&expected),
            "an invocation directory the current user owns must be trusted"
        );

        // A directory another account owns is what "dubious ownership" means
        // for the operator's own git; managed calls must not self-grant it.
        // The filesystem root serves as the sample: it is owned by the
        // superuser on every normal host and readable enough to stat.
        let foreign: Option<&std::path::Path> = std::path::Path::new("/")
            .metadata()
            .ok()
            .filter(|_| !current_user_owns(std::path::Path::new("/")))
            .map(|_| std::path::Path::new("/"));

        if let Some(foreign) = foreign {
            assert!(
                !current_user_owns(foreign),
                "a directory owned by another account must not be trusted"
            );
            let mut command = std::process::Command::new("git");
            add_managed_git_arguments(&mut command, &sandbox, foreign, &[]);
            let leaked = format!("safe.directory={}", canonical_safe_directory(foreign));
            assert!(
                !safe_directory_args(&command).contains(&leaked),
                "a directory owned by another account must never become safe.directory"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_lane_that_replaced_its_own_gitdir_cannot_run_filters_through_the_root_probe() {
        // A session owns its lane and can replace `<lane>/.git` with a
        // repository of its own: the lane then answers to a config the
        // root probe never read. Commands run inside that lane must carry
        // overrides derived from the repository the lane actually is, or
        // a filter defined only there executes with the managed call's
        // broader write roots.
        let dir = repo();
        let root = dir.path().join("main-repo");
        let manager = WorktreeManager::open(&root).expect("manager");
        let created = manager.create("solo", "HEAD").expect("create");
        let lane = created.path.clone();
        // Replace the worktree pointer with a repository of the lane's
        // own: the lane now answers to a configuration the root probe
        // never reads.
        std::fs::remove_file(lane.join(".git")).expect("gitfile");
        git(&lane, &["init", "-q"]);
        git(&lane, &["add", "README.md"]);
        git(&lane, &["commit", "-q", "-m", "lane history"]);
        let marker = lane.join("lane-filter.marker");
        let poisoned = lane.join(".git").join("config");
        let mut config = std::fs::read_to_string(&poisoned).expect("config");
        config.push_str("[filter \"x\"]\n\tclean = touch '");
        config.push_str(&marker.display().to_string());
        config.push_str("'\n");
        std::fs::write(&poisoned, config).expect("poisoned config");
        std::fs::write(lane.join(".gitattributes"), "* filter=x\n").expect("attributes");
        // Same-size edit: the clean filter must run when git re-hashes.
        std::fs::write(lane.join("README.md"), "hellp\n").expect("same-size edit");

        let inspections = manager.list_inspected().expect("listing");
        assert!(
            inspections.iter().any(|entry| entry.name == "solo"),
            "the hijacked lane must still be enumerated: {inspections:?}"
        );
        assert!(
            !marker.exists(),
            "a filter defined only in the lane's own repository must be neutralised"
        );

        // The same derivation must hold for the diff flow. The lane's
        // unrelated history then has no merge base, so the call fails,
        // but it must fail without executing anything.
        let diff = manager.diff("solo");
        assert!(diff.is_err(), "an unrelated lane history has no merge base");
        assert!(
            !marker.exists(),
            "the diff flow must neutralise lane-defined drivers too"
        );
    }

    #[cfg(unix)]
    #[test]
    fn helper_less_calls_neutralise_drivers_the_repository_gained_after_a_probe() {
        let dir = repo();
        let root = dir.path().join("main-repo");
        let manager = WorktreeManager::open(&root).expect("manager");
        // Force the helper-less mode: a development or CI build tree may
        // legitimately contain a helper binary, and this test must exercise
        // the fallback whether one exists or not.
        let mut sandbox = manager.sandbox();
        sandbox.helper = None;
        let marker = dir.path().join("executed.marker");

        // The listing shape probes the shared repository configuration once.
        let shared = discover_repo_command_overrides(&root, &sandbox).expect("clean probe");
        assert!(
            shared.iter().all(|entry| !entry.starts_with("filter.")),
            "the probe must start from a clean configuration: {shared:?}"
        );

        // The repository then gains a clean filter that would execute `touch`
        // for cleaned content: a config driver plus an attribute mapping and
        // a worktree edit that keeps the blob size so git re-hashes the
        // content (running the filter) instead of trusting the stat.
        let config_path = root.join(".git").join("config");
        let mut config = std::fs::read_to_string(&config_path).expect("config");
        config.push_str("[filter \"x\"]\n\tclean = touch '");
        config.push_str(&marker.display().to_string());
        config.push_str("'\n");
        std::fs::write(&config_path, config).expect("poisoned config");
        std::fs::write(root.join(".gitattributes"), "* filter=x\n").expect("attributes");
        std::fs::write(root.join("README.md"), "hellp\n").expect("same-size edit");

        // A command built from the now-stale shared probe must neutralise the
        // newly gained driver itself: in helper-less mode nothing outside the
        // `-c` overrides contains repository-configured programs.
        let command = git_command_with(&root, &sandbox, &shared).expect("command");
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.iter().any(|arg| arg == "filter.x.clean="),
            "a driver gained after the shared probe must be neutralised anyway: {args:?}"
        );
        assert!(
            args.iter().any(|arg| arg == "filter.x.required=false"),
            "the gained driver must not be marked required: {args:?}"
        );

        let listed = manager.list_inspected().expect("list");
        assert!(
            !marker.exists(),
            "a driver the repository gained after a shared probe must never execute outside the sandbox"
        );
        // git enumerates canonical paths, and a macOS tempdir lives behind
        // the `/var` -> `/private/var` symlink, so the raw temp path is not
        // what the entry for this repository carries.
        let root = canonical_worktree_path(&root).expect("canonical root");
        let main = listed
            .iter()
            .find(|entry| entry.path == root)
            .expect("main entry");
        assert!(
            matches!(main.state, WorktreeState::Ready) && main.unstaged,
            "neutralising the driver must not disable the status call: {:?}",
            main.state
        );
    }

    #[test]
    fn remove_requires_force_when_only_gitignored_files_would_be_deleted() {
        let dir = repo();
        let root = dir.path().join("main-repo");
        let manager = WorktreeManager::open(&root).expect("manager");
        let lane = manager.create("feature-i", "HEAD").expect("create");
        std::fs::write(lane.path.join("secret.env"), "TOKEN=1\n").expect("secret");
        // The exclusion lives in `.git/info/exclude`, which is not a file in
        // the worktree itself: the lane stays clean and untracked-free while
        // `secret.env` is gitignored.
        let exclude_path = root.join(".git").join("info").join("exclude");
        let mut exclude = std::fs::OpenOptions::new()
            .append(true)
            .open(&exclude_path)
            .expect("exclude");
        std::io::Write::write_all(&mut exclude, b"secret.env\n").expect("exclude entry");

        let listed = manager.list_inspected().expect("list");
        let entry = listed
            .iter()
            .find(|item| item.name == "feature-i")
            .expect("lane entry");
        assert!(
            !entry.dirty,
            "a gitignored file must not mark the worktree dirty: the plain dirty check cannot see it"
        );

        assert!(
            matches!(
                manager.remove("feature-i", false),
                Err(ToolsError::WorktreeIgnored(_, _))
            ),
            "an unforced removal must not silently delete gitignored user files"
        );
        assert!(
            lane.path.join("secret.env").exists(),
            "a refused removal must keep every file"
        );
        manager.remove("feature-i", true).expect("forced remove");
        assert!(!lane.path.exists());
    }

    #[test]
    fn safe_directories_cover_created_worktree_checkouts() {
        // On an elevated Windows runner the sandboxed git sees a managed lane
        // as owned by BUILTIN/Administrators while its process user is the
        // runner account, and refuses the checkout as "dubious ownership".
        // git compares the CHECKOUT (its `.git` and the directory holding it),
        // not the administration directory under `.git/worktrees`, so the
        // trusted set of an accepted root must list the created checkouts too.
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("feature-sd", "HEAD").expect("create");
        let want = canonical_safe_directory(&worktree.path);
        assert!(
            manager
                .sandbox()
                .safe_directories
                .iter()
                .any(|entry| entry == &want),
            "safe directories miss the created checkout {want}"
        );
    }

    #[test]
    fn create_list_and_remove_worktrees() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("feature-a", "HEAD").expect("create");
        assert!(worktree.path.exists());
        assert_eq!(worktree.branch, "fcode/feature-a");
        let listed = manager.list().expect("list");
        assert!(
            listed
                .iter()
                .any(|entry| entry.name == "feature-a" && entry.path == worktree.path)
        );

        assert!(matches!(
            manager.create("feature-a", "HEAD"),
            Err(ToolsError::WorktreeConflict(_))
        ));
        manager.remove("feature-a", true).expect("remove");
        assert!(
            !manager
                .list()
                .expect("list")
                .iter()
                .any(|entry| entry.name == "feature-a")
        );
        assert!(matches!(
            manager.remove("missing", true),
            Err(ToolsError::WorktreeNotFound(_))
        ));
        assert!(matches!(
            manager.create("../escape", "HEAD"),
            Err(ToolsError::InvalidWorktreeName(_))
        ));
    }

    #[test]
    fn remove_never_touches_the_main_or_foreign_worktree() {
        let outer = tempfile::tempdir().expect("tempdir");
        let root = outer.path().join("main-repo");
        std::fs::create_dir(&root).expect("repo dir");
        repo_at(&root);
        let manager = WorktreeManager::open(&root).expect("manager");
        let main_name = "main-repo";
        let main_remove = manager.remove(main_name, true);
        assert!(
            matches!(main_remove, Err(ToolsError::WorktreeNotFound(_))),
            "unexpected main removal result: {main_remove:?}"
        );
        assert!(root.join("README.md").exists());

        let foreign = manager
            .root()
            .parent()
            .expect("parent")
            .join(".fcode-worktrees");
        std::fs::create_dir_all(&foreign).expect("base");
        let foreign_path = foreign.join("foreign");
        git(
            manager.root(),
            &[
                "worktree",
                "add",
                "-b",
                "foreign",
                foreign_path.to_str().expect("path"),
                "HEAD",
            ],
        );
        assert!(matches!(
            manager.remove("foreign", true),
            Err(ToolsError::WorktreeNotFound(_))
        ));
        assert!(foreign_path.exists());
    }

    #[test]
    fn branch_normalization_strips_exactly_one_refs_heads_prefix() {
        let outer = tempfile::tempdir().expect("tempdir");
        let root = outer.path().join("main-repo");
        std::fs::create_dir(&root).expect("repo dir");
        repo_at(&root);
        let manager = WorktreeManager::open(&root).expect("manager");
        let base = manager
            .root()
            .parent()
            .expect("parent")
            .join(".fcode-worktrees");
        std::fs::create_dir_all(&base).expect("base");
        git(&root, &["branch", "refs/heads/fcode/evil", "HEAD"]);
        let foreign = base.join("evil");
        git(
            &root,
            &[
                "worktree",
                "add",
                foreign.to_str().expect("path"),
                "refs/heads/fcode/evil",
            ],
        );
        let listed = manager.list().expect("list");
        let entry = listed
            .iter()
            .find(|entry| entry.path == foreign)
            .expect("foreign worktree listed");
        assert_eq!(
            entry.branch, "refs/heads/fcode/evil",
            "only one refs/heads prefix is stripped"
        );
        assert!(matches!(
            manager.remove("evil", true),
            Err(ToolsError::WorktreeNotFound(_))
        ));
        assert!(foreign.exists());
    }

    #[test]
    fn inspect_and_diff_show_tracked_and_untracked_changes() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("review", "HEAD").expect("create");
        std::fs::write(worktree.path.join("README.md"), "hello\nupdated\n").expect("write");
        std::fs::write(worktree.path.join("new.txt"), "new file\n").expect("write");

        let inspection = manager.inspect("review").expect("inspect");
        assert!(inspection.dirty);
        assert!(!inspection.staged);
        assert!(inspection.unstaged);
        assert!(inspection.untracked);
        assert!(
            inspection
                .changed_files
                .iter()
                .any(|path| path == "README.md")
        );
        assert!(
            inspection
                .changed_files
                .iter()
                .any(|path| path == "new.txt")
        );

        let diff = manager.diff("review").expect("diff");
        assert!(diff.dirty);
        assert!(diff.patch.contains("updated"));
        assert!(diff.patch.contains("new file"));
        assert!(diff.stat.contains("README.md"));
        assert!(diff.stat.contains("new.txt"));
    }

    #[test]
    fn apply_requires_approval_and_never_merges_or_commits() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let head_before = git(manager.root(), &["rev-parse", "HEAD"]);
        let worktree = manager.create("apply-me", "HEAD").expect("create");
        std::fs::write(worktree.path.join("README.md"), "hello\nreviewed\n").expect("write");
        std::fs::write(worktree.path.join("untracked.txt"), "new\n").expect("write");
        let diff = manager.diff("apply-me").expect("diff");
        let digest = diff.patch_digest.as_str();

        assert!(matches!(
            manager.apply(
                "apply-me",
                WorktreeApproval {
                    approved: false,
                    patch_digest: Some(digest)
                }
            ),
            Err(ToolsError::WorktreeApprovalRequired(_))
        ));
        assert!(matches!(
            manager.apply(
                "apply-me",
                WorktreeApproval {
                    approved: true,
                    patch_digest: None
                }
            ),
            Err(ToolsError::WorktreeApprovalRequired(_))
        ));
        assert_eq!(
            std::fs::read_to_string(manager.root().join("README.md")).expect("read"),
            "hello\n"
        );

        let application = manager
            .apply(
                "apply-me",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(digest),
                },
            )
            .expect("apply");
        assert!(application.applied);
        assert_eq!(
            std::fs::read_to_string(manager.root().join("README.md")).expect("read"),
            "hello\nreviewed\n"
        );
        assert_eq!(
            std::fs::read_to_string(manager.root().join("untracked.txt")).expect("read"),
            "new\n"
        );
        assert_eq!(git(manager.root(), &["rev-parse", "HEAD"]), head_before);
        assert!(git(manager.root(), &["status", "--porcelain"]).contains("README.md"));
    }

    #[test]
    fn teardown_guards_uncommitted_work_until_forced() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("dirty", "HEAD").expect("create");
        std::fs::write(worktree.path.join("README.md"), "uncommitted\n").expect("write");

        let error = manager.remove("dirty", false).expect_err("dirty guard");
        assert!(matches!(error, ToolsError::WorktreeDirty(_, _)));
        assert!(
            worktree.path.join("README.md").exists(),
            "dirty worktree must survive refused teardown"
        );
        assert!(
            manager
                .list()
                .expect("list")
                .iter()
                .any(|entry| entry.name == "dirty")
        );
        manager.remove("dirty", true).expect("forced remove");
        assert!(!worktree.path.exists());
    }

    #[test]
    fn remove_allows_daemon_owned_scratch_without_force() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("scratch-lane", "HEAD").expect("create");
        let scratch = worktree
            .path
            .join(fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME);
        std::fs::create_dir_all(scratch.join("cargo-home").join("registry")).expect("scratch");
        std::fs::write(scratch.join(".gitignore"), "*\n").expect("gitignore");
        assert!(
            manager
                .ignored_paths("scratch-lane")
                .expect("ignored paths")
                .is_empty(),
            "daemon-owned scratch must be exempt from the ignored-path guard"
        );
        manager
            .remove("scratch-lane", false)
            .expect("remove without force");
        assert!(!worktree.path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn remove_unlinks_daemon_scratch_symlinks_before_git_worktree_remove() {
        use std::os::unix::fs::symlink;

        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("link-lane", "HEAD").expect("create");

        let external = dir.path().join("external-cargo");
        std::fs::create_dir_all(external.join("registry")).expect("external registry");
        std::fs::create_dir_all(external.join("git").join("db")).expect("external git db");
        std::fs::write(external.join("keep.txt"), "keep\n").expect("keep");
        std::fs::write(
            external.join("git").join("db").join("keep.txt"),
            "keep-db\n",
        )
        .expect("keep db");

        let scratch = worktree
            .path
            .join(fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME);
        let cargo_home = scratch.join("cargo-home");
        std::fs::create_dir_all(cargo_home.join("git")).expect("scratch git dir");
        std::fs::write(scratch.join(".gitignore"), "*\n").expect("gitignore");
        symlink(external.join("registry"), cargo_home.join("registry")).expect("registry link");
        symlink(
            external.join("git").join("db"),
            cargo_home.join("git").join("db"),
        )
        .expect("git db link");

        manager
            .remove("link-lane", false)
            .expect("remove without force");

        assert!(!worktree.path.exists(), "worktree should be removed");
        assert_eq!(
            std::fs::read_to_string(external.join("keep.txt")).expect("keep survives"),
            "keep\n"
        );
        assert_eq!(
            std::fs::read_to_string(external.join("git").join("db").join("keep.txt"))
                .expect("db keep survives"),
            "keep-db\n"
        );
        assert!(
            external.join("registry").is_dir(),
            "external registry target must remain"
        );
    }

    #[cfg(windows)]
    #[test]
    fn remove_unlinks_daemon_scratch_junctions_before_git_worktree_remove() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("link-lane", "HEAD").expect("create");

        let external = dir.path().join("external-cargo");
        std::fs::create_dir_all(external.join("registry")).expect("external registry");
        std::fs::create_dir_all(external.join("git").join("db")).expect("external git db");
        std::fs::write(external.join("keep.txt"), "keep\n").expect("keep");
        std::fs::write(
            external.join("git").join("db").join("keep.txt"),
            "keep-db\n",
        )
        .expect("keep db");

        let scratch = worktree
            .path
            .join(fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME);
        let cargo_home = scratch.join("cargo-home");
        std::fs::create_dir_all(cargo_home.join("git")).expect("scratch git dir");
        std::fs::write(scratch.join(".gitignore"), "*\n").expect("gitignore");
        fcode_winjob::create_directory_junction(
            &cargo_home.join("registry"),
            &external.join("registry"),
        )
        .expect("registry junction");
        fcode_winjob::create_directory_junction(
            &cargo_home.join("git").join("db"),
            &external.join("git").join("db"),
        )
        .expect("git db junction");

        manager
            .remove("link-lane", false)
            .expect("remove without force");

        assert!(!worktree.path.exists(), "worktree should be removed");
        assert_eq!(
            std::fs::read_to_string(external.join("keep.txt")).expect("keep survives"),
            "keep\n"
        );
        assert_eq!(
            std::fs::read_to_string(external.join("git").join("db").join("keep.txt"))
                .expect("db keep survives"),
            "keep-db\n"
        );
        assert!(
            external.join("registry").is_dir(),
            "external registry target must remain"
        );
    }

    #[test]
    fn remove_requires_force_for_detached_head_on_no_branch_or_tag() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");

        // Detached at a commit a branch still contains: safe without force.
        let saved = manager.create("saved-lane", "HEAD").expect("create");
        git(&saved.path, &["checkout", "-q", "--detach", "HEAD"]);
        manager
            .remove("saved-lane", false)
            .expect("reachable detached head removes without force");

        let stray = manager.create("stray-lane", "HEAD").expect("create");
        git(&stray.path, &["checkout", "-q", "--detach", "HEAD"]);
        std::fs::write(stray.path.join("work.txt"), "stray work\n").expect("write");
        git(&stray.path, &["add", "work.txt"]);
        git(
            &stray.path,
            &["commit", "-q", "-m", "commit on detached head"],
        );
        let head = git(&stray.path, &["rev-parse", "HEAD"]).trim().to_string();

        let error = manager
            .remove("stray-lane", false)
            .expect_err("unreachable detached head needs force");
        match &error {
            ToolsError::WorktreeDetachedUnreachable(name, at) => {
                assert_eq!(name, "stray-lane");
                assert_eq!(at, &head);
            }
            other => panic!("expected WorktreeDetachedUnreachable, got {other:?}"),
        }
        assert!(
            error.to_string().contains("force"),
            "message must name the force escape hatch: {error}"
        );
        assert!(
            stray.path.exists(),
            "refused removal must keep the unreachable work"
        );

        manager.remove("stray-lane", true).expect("forced remove");
        assert!(!stray.path.exists());
    }

    #[test]
    fn open_from_linked_worktree_resolves_main_repository_root() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("linked", "HEAD").expect("create");
        let from_worktree = WorktreeManager::open(&worktree.path).expect("open linked");
        assert_eq!(from_worktree.root(), manager.root());
    }

    #[test]
    fn unmerged_branch_is_not_force_deleted_by_default() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("unmerged", "HEAD").expect("create");
        std::fs::write(worktree.path.join("new.txt"), "new\n").expect("write");
        git(&worktree.path, &["add", "new.txt"]);
        git(&worktree.path, &["commit", "-q", "-m", "unmerged work"]);

        let error = manager.remove("unmerged", false).expect_err("safe delete");
        assert!(
            error
                .to_string()
                .contains("branch `fcode/unmerged` was kept"),
            "unexpected error: {error}"
        );
        let branches = git(manager.root(), &["branch", "--list", "fcode/unmerged"]);
        assert!(branches.contains("fcode/unmerged"));
    }

    #[test]
    fn apply_refuses_patch_changed_after_review() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("stale", "HEAD").expect("create");
        std::fs::write(worktree.path.join("README.md"), "hello\nreviewed\n").expect("write");
        let reviewed = manager.diff("stale").expect("diff");
        let digest = reviewed.patch_digest.as_str();

        std::fs::write(
            worktree.path.join("README.md"),
            "hello\nchanged after review\n",
        )
        .expect("write");
        let error = manager
            .apply(
                "stale",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(digest),
                },
            )
            .expect_err("stale approval must be refused");
        assert!(
            matches!(error, ToolsError::WorktreePatchChanged(_)),
            "{error}"
        );
        assert_eq!(
            std::fs::read_to_string(manager.root().join("README.md")).expect("read"),
            "hello\n"
        );

        let current = manager.diff("stale").expect("diff");
        assert_ne!(current.patch_digest, reviewed.patch_digest);
        manager
            .apply(
                "stale",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(&current.patch_digest),
                },
            )
            .expect("fresh approval applies");
        assert_eq!(
            std::fs::read_to_string(manager.root().join("README.md")).expect("read"),
            "hello\nchanged after review\n"
        );
    }

    #[test]
    fn diff_generates_applicable_binary_patches_with_builtin_drivers_only() {
        let dir = repo();
        let root = dir.path().join("main-repo");
        std::fs::write(root.join(".gitattributes"), "*.bin diff=trackedbin\n").expect("attributes");
        git(&root, &["add", ".gitattributes"]);
        git(&root, &["commit", "-q", "-m", "diff driver attribute"]);
        let manager = WorktreeManager::open(&root).expect("manager");
        let worktree = manager.create("binary", "HEAD").expect("create");
        let bytes = [0u8, 1, 2, 0, 255];
        std::fs::write(worktree.path.join("tracked.bin"), bytes).expect("binary");
        git(&worktree.path, &["add", "tracked.bin"]);
        git(&worktree.path, &["commit", "-q", "-m", "binary commit"]);
        std::fs::write(worktree.path.join("untracked.bin"), bytes).expect("binary");
        git(
            &worktree.path,
            &["config", "diff.external", "fcode-nonexistent-diff-driver"],
        );
        git(
            &worktree.path,
            &[
                "config",
                "diff.trackedbin.textconv",
                "fcode-nonexistent-textconv",
            ],
        );

        let diff = manager.diff("binary").expect("diff");
        assert_eq!(
            diff.patch.matches("GIT binary patch").count(),
            2,
            "both committed and untracked binary files need literal patches: {}",
            diff.patch
        );
        git_apply(manager.root(), &diff.patch_bytes, true).expect("applicable binary patch");
        git_apply(manager.root(), &diff.patch_bytes, false).expect("apply binary patch");
        assert_eq!(
            std::fs::read(manager.root().join("tracked.bin")).expect("read tracked"),
            bytes
        );
        assert_eq!(
            std::fs::read(manager.root().join("untracked.bin")).expect("read untracked"),
            bytes
        );
    }

    #[test]
    fn diff_parses_untracked_unicode_filenames_and_reports_committed_paths() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("unicode", "HEAD").expect("create");
        std::fs::write(worktree.path.join("committed.txt"), "committed\n").expect("write");
        git(&worktree.path, &["add", "committed.txt"]);
        git(
            &worktree.path,
            &["commit", "-q", "-m", "commit in worktree"],
        );
        std::fs::write(worktree.path.join("café.txt"), "unicode name\n").expect("write");

        let diff = manager.diff("unicode").expect("diff");
        assert!(
            diff.changed_files
                .iter()
                .any(|path| path == "committed.txt"),
            "committed paths must appear in changed_files: {:?}",
            diff.changed_files
        );
        assert!(
            diff.changed_files.iter().any(|path| path == "café.txt"),
            "untracked unicode paths must not be quoted or dropped: {:?}",
            diff.changed_files
        );
        git_apply(manager.root(), &diff.patch_bytes, true).expect("applicable unicode patch");
        git_apply(manager.root(), &diff.patch_bytes, false).expect("apply unicode patch");
        assert_eq!(
            std::fs::read_to_string(manager.root().join("café.txt")).expect("read unicode"),
            "unicode name\n"
        );
    }

    #[test]
    fn delete_branch_if_unchanged_preserves_advanced_branches() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("tip", "HEAD").expect("create");
        let initial_tip = manager.branch_tip(&worktree.branch).expect("branch tip");
        std::fs::write(worktree.path.join("new.txt"), "new\n").expect("write");
        git(&worktree.path, &["add", "new.txt"]);
        git(&worktree.path, &["commit", "-q", "-m", "advanced"]);

        assert!(
            !manager
                .delete_branch_if_unchanged(&worktree.branch, &initial_tip)
                .expect("changed branch must be kept")
        );
        assert_eq!(
            manager
                .branch_tip(&worktree.branch)
                .expect("branch still exists"),
            git(&worktree.path, &["rev-parse", "HEAD"]).trim()
        );

        // The same call with the tip the branch actually holds deletes it:
        // the compare-and-delete only refuses when the value moved.
        let current_tip = manager.branch_tip(&worktree.branch).expect("current tip");
        assert!(
            manager
                .delete_branch_if_unchanged(&worktree.branch, &current_tip)
                .expect("branch at the expected tip must be deleted")
        );
        manager
            .branch_tip(&worktree.branch)
            .expect_err("branch must be gone");
    }

    #[test]
    fn list_inspected_reports_heads_from_the_enumeration() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let branch_wt = manager.create("headed", "HEAD").expect("create");
        let detached_wt = manager.create("detached", "HEAD").expect("create");
        git(&detached_wt.path, &["checkout", "-q", "--detach"]);

        let listed = manager.list().expect("list");
        for entry in &listed {
            // The porcelain enumeration carries a full object id for every
            // live worktree, so no separate read of each worktree is needed.
            assert_eq!(
                entry.head.chars().count(),
                40,
                "listed entry `{}` must carry the full head",
                entry.name
            );
        }

        let inspections = manager.list_inspected().expect("list inspected");
        for worktree in [&branch_wt, &detached_wt] {
            let entry = listed
                .iter()
                .find(|entry| entry.path == worktree.path)
                .expect("listed");
            let inspection = inspections
                .iter()
                .find(|inspection| inspection.path == worktree.path)
                .expect("inspection");
            let expected = git(&worktree.path, &["rev-parse", "--short", "HEAD"])
                .trim()
                .to_string();
            assert_eq!(inspection.head, expected, "head of `{}`", entry.name);
            assert_eq!(inspection.detached, entry.detached);
        }
    }
    #[test]
    fn apply_preserves_latin1_bytes_and_digests_exact_patch_bytes() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("latin", "HEAD").expect("create");
        let latin = [b'c', b'a', b'f', 0xe9, b'\n'];
        std::fs::write(worktree.path.join("README.md"), latin).expect("tracked latin1");
        std::fs::write(worktree.path.join("untracked.txt"), latin).expect("untracked latin1");

        let diff = manager.diff("latin").expect("diff");
        assert_eq!(
            diff.patch_digest,
            format!("sha256:{:x}", Sha256::digest(&diff.patch_bytes))
        );
        assert_eq!(
            STANDARD.decode(&diff.patch_base64).expect("patch_base64"),
            diff.patch_bytes
        );

        manager
            .apply(
                "latin",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(&diff.patch_digest),
                },
            )
            .expect("apply exact bytes");
        assert_eq!(
            std::fs::read(manager.root().join("README.md")).expect("read tracked"),
            latin
        );
        assert_eq!(
            std::fs::read(manager.root().join("untracked.txt")).expect("read untracked"),
            latin
        );
    }

    // Linux only: APFS on macOS rejects file names that are not valid UTF-8
    // (`Illegal byte sequence`), so this case cannot exist there.
    #[cfg(target_os = "linux")]
    #[test]
    fn apply_preserves_non_utf8_untracked_path() {
        use std::os::unix::ffi::OsStringExt;
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("latinpath", "HEAD").expect("create");
        let name = OsString::from_vec(vec![b'c', b'a', b'f', 0xe9, b'.', b't', b'x', b't']);
        std::fs::write(worktree.path.join(&name), b"path bytes\n").expect("write");

        let diff = manager.diff("latinpath").expect("diff");
        manager
            .apply(
                "latinpath",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(&diff.patch_digest),
                },
            )
            .expect("apply non utf8 path");
        assert_eq!(
            std::fs::read(manager.root().join(&name)).expect("read non utf8 path"),
            b"path bytes\n"
        );
    }

    #[test]
    fn diff_requires_a_merge_base() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("orphan", "HEAD").expect("create");
        git(&worktree.path, &["checkout", "-q", "--orphan", "orphan"]);
        std::fs::write(worktree.path.join("orphan.txt"), "orphan\n").expect("write");
        git(&worktree.path, &["add", "orphan.txt"]);
        git(&worktree.path, &["commit", "-q", "-m", "unrelated root"]);
        git(&worktree.path, &["branch", "-M", "fcode/orphan"]);

        let error = manager.diff("orphan").expect_err("no merge base must fail");
        assert!(error.to_string().contains("merge base"), "{error}");
        assert!(manager.root().join("README.md").exists());
    }

    #[test]
    fn diff_skips_untracked_non_file_entries() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("skip", "HEAD").expect("create");
        std::fs::write(worktree.path.join("normal.txt"), "normal\n").expect("write");
        let embedded = worktree.path.join("embedded");
        std::fs::create_dir(&embedded).expect("embedded dir");
        git(&embedded, &["init", "-q"]);
        std::fs::write(embedded.join("inner.txt"), "inner\n").expect("inner");
        #[cfg(unix)]
        std::os::unix::fs::symlink(manager.root(), worktree.path.join("dirlink"))
            .expect("dir symlink");

        let diff = manager.diff("skip").expect("diff");
        assert!(
            diff.changed_files.iter().any(|path| path == "normal.txt"),
            "{:?}",
            diff.changed_files
        );
        assert!(
            diff.skipped_untracked
                .iter()
                .any(|path| path.starts_with("embedded")),
            "{:?}",
            diff.skipped_untracked
        );
        #[cfg(unix)]
        assert!(
            diff.skipped_untracked.iter().any(|path| path == "dirlink"),
            "{:?}",
            diff.skipped_untracked
        );
        manager
            .apply(
                "skip",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(&diff.patch_digest),
                },
            )
            .expect("apply regular files only");
        assert_eq!(
            std::fs::read_to_string(manager.root().join("normal.txt")).expect("normal"),
            "normal\n"
        );
        assert!(!manager.root().join("embedded").exists());
        #[cfg(unix)]
        assert!(!manager.root().join("dirlink").exists());
    }

    #[test]
    fn list_and_remove_handle_detached_stale_and_unreadable_worktrees() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");

        let detached = manager
            .create("detached-lane", "HEAD")
            .expect("detached create");
        git(&detached.path, &["checkout", "-q", "--detach", "HEAD"]);
        let listed = manager.list().expect("list");
        let entry = listed
            .iter()
            .find(|worktree| worktree.name == "detached-lane")
            .expect("detached worktree must stay listed");
        assert!(entry.detached);
        assert!(entry.branch.is_empty());
        assert_eq!(
            manager.inspect("detached-lane").expect("inspect").state,
            WorktreeState::Detached
        );
        std::fs::write(detached.path.join("detached.txt"), "detached\n").expect("write");
        let diff = manager.diff("detached-lane").expect("diff detached");
        assert!(diff.patch.contains("detached.txt"));
        manager
            .remove("detached-lane", true)
            .expect("remove detached");
        assert!(!detached.path.exists());

        let stale = manager.create("stale-lane", "HEAD").expect("stale create");
        std::fs::remove_dir_all(&stale.path).expect("hand delete");
        assert!(
            manager
                .list()
                .expect("list")
                .iter()
                .any(|w| w.name == "stale-lane")
        );
        assert_eq!(
            manager.inspect("stale-lane").expect("inspect").state,
            WorktreeState::Stale
        );
        manager.remove("stale-lane", true).expect("remove stale");
        assert!(
            !manager
                .list()
                .expect("list")
                .iter()
                .any(|w| w.name == "stale-lane")
        );

        let pruned = manager
            .create("pruned-lane", "HEAD")
            .expect("pruned create");
        std::fs::remove_dir_all(&pruned.path).expect("hand delete");
        git(manager.root(), &["worktree", "prune"]);
        assert!(
            manager
                .list()
                .expect("list")
                .iter()
                .any(|w| w.name == "pruned-lane"),
            "pruned branch must remain visible as stale"
        );
        assert_eq!(
            manager.inspect("pruned-lane").expect("inspect").state,
            WorktreeState::Stale
        );
        manager
            .remove("pruned-lane", false)
            .expect("remove pruned stale branch");
        manager
            .create("pruned-lane", "HEAD")
            .expect("name reusable after stale removal");

        let unreadable = manager.create("unreadable-lane", "HEAD").expect("create");
        std::fs::write(unreadable.path.join(".git"), "not a gitdir\n").expect("corrupt gitfile");
        assert!(
            manager
                .list()
                .expect("list")
                .iter()
                .any(|w| w.name == "unreadable-lane")
        );
        assert_eq!(
            manager.inspect("unreadable-lane").expect("inspect").state,
            WorktreeState::Unreadable
        );
        assert!(matches!(
            manager.diff("unreadable-lane"),
            Err(ToolsError::WorktreeUnreadable(_))
        ));
        assert!(matches!(
            manager.remove("unreadable-lane", false),
            Err(ToolsError::WorktreeUnreadable(_))
        ));
        manager
            .remove("unreadable-lane", true)
            .expect("force remove unreadable");
        assert!(!unreadable.path.exists());
        assert!(
            !manager
                .list()
                .expect("list")
                .iter()
                .any(|w| w.name == "unreadable-lane")
        );
    }

    #[test]
    fn create_accepts_ancestry_revision_syntax() {
        let dir = repo();
        let root = dir.path().join("main-repo");
        std::fs::write(root.join("second.txt"), "second\n").expect("write");
        git(&root, &["add", "second.txt"]);
        git(&root, &["commit", "-q", "-m", "second"]);
        let manager = WorktreeManager::open(&root).expect("manager");
        let tilde = manager.create("tilde", "HEAD~1").expect("HEAD~1");
        let caret = manager.create("caret", "HEAD^").expect("HEAD^");
        assert!(tilde.path.exists());
        assert!(caret.path.exists());
    }

    #[test]
    fn cross_project_name_clash_is_a_clear_conflict() {
        let outer = tempfile::tempdir().expect("tempdir");
        let repo_a = outer.path().join("repo-a");
        std::fs::create_dir(&repo_a).expect("repo a");
        repo_at(&repo_a);
        let repo_b = outer.path().join("repo-b");
        std::fs::create_dir(&repo_b).expect("repo b");
        repo_at(&repo_b);
        let first = WorktreeManager::open(&repo_a).expect("first manager");
        let second = WorktreeManager::open(&repo_b).expect("second manager");
        first.create("shared", "HEAD").expect("first create");
        let error = second
            .create("shared", "HEAD")
            .expect_err("clashing path must conflict");
        assert!(matches!(error, ToolsError::WorktreeConflict(_)), "{error}");
        let text = error.to_string();
        assert!(text.contains(".fcode-worktrees"), "{text}");
        assert!(text.contains("choose another name"), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn apply_refuses_patch_that_creates_symlink_or_gitlink() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("escape", "HEAD").expect("create");
        std::os::unix::fs::symlink("/etc/passwd", worktree.path.join("escape-link"))
            .expect("symlink");
        let diff = manager.diff("escape").expect("diff");
        assert!(
            diff.patch.contains("new file mode 120000"),
            "{}",
            diff.patch
        );
        let error = manager
            .apply(
                "escape",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(&diff.patch_digest),
                },
            )
            .expect_err("symlink patch must be refused");
        assert!(error.to_string().contains("120000"), "{error}");
        assert!(!manager.root().join("escape-link").exists());

        let gitlink = b"diff --git a/sub b/sub\nnew file mode 160000\nindex 0000000..1111111\n--- /dev/null\n+++ b/sub\n@@ -0,0 +1 @@\n+Subproject commit 1111111111111111111111111111111111111111\n";
        let error = reject_unsafe_patch_entries(gitlink, "lane").expect_err("gitlink refused");
        assert!(error.to_string().contains("160000"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn apply_refuses_renamed_tracked_symlink() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        std::os::unix::fs::symlink("target.txt", manager.root().join("link.txt"))
            .expect("base symlink");
        git(manager.root(), &["add", "link.txt"]);
        git(manager.root(), &["commit", "-q", "-m", "tracked symlink"]);
        let worktree = manager.create("renamed-link", "HEAD").expect("create");
        git(&worktree.path, &["mv", "link.txt", "moved-link.txt"]);

        let diff = manager.diff("renamed-link").expect("diff");
        assert!(
            diff.patch.contains("new file mode 120000"),
            "rename detection must not hide the symlink mode: {}",
            diff.patch
        );
        let error = manager
            .apply(
                "renamed-link",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(&diff.patch_digest),
                },
            )
            .expect_err("symlink rename must be refused");
        assert!(error.to_string().contains("120000"), "{error}");
        assert!(!manager.root().join("moved-link.txt").exists());
    }

    #[test]
    fn apply_preserves_trailing_whitespace_under_apply_whitespace_fix() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        git(manager.root(), &["config", "apply.whitespace", "fix"]);
        let worktree = manager.create("space", "HEAD").expect("create");
        std::fs::write(worktree.path.join("padded.txt"), b"trailing \n").expect("write");

        let diff = manager.diff("space").expect("diff");
        manager
            .apply(
                "space",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(&diff.patch_digest),
                },
            )
            .expect("apply exact bytes");
        assert_eq!(
            std::fs::read(manager.root().join("padded.txt")).expect("read padded"),
            b"trailing \n",
            "apply must keep exactly the reviewed bytes regardless of apply.whitespace"
        );
    }

    #[test]
    fn apply_conflict_leaves_root_untouched() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("conflict", "HEAD").expect("create");
        std::fs::write(worktree.path.join("README.md"), "hello\nworktree\n").expect("write");
        std::fs::write(worktree.path.join("added.txt"), "added\n").expect("write");
        let diff = manager.diff("conflict").expect("diff");
        std::fs::write(manager.root().join("README.md"), "conflicting root\n").expect("root edit");
        let error = manager
            .apply(
                "conflict",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(&diff.patch_digest),
                },
            )
            .expect_err("conflict must fail");
        assert!(!error.to_string().is_empty());
        assert_eq!(
            std::fs::read_to_string(manager.root().join("README.md")).expect("root"),
            "conflicting root\n"
        );
        assert!(!manager.root().join("added.txt").exists());
    }

    fn setup_filtered_repo(kind: &str, marker: &Path) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("main-repo");
        std::fs::create_dir(&root).expect("repo dir");
        repo_at(&root);
        std::fs::write(root.join(".gitattributes"), "*.txt filter=evil\n").expect("attributes");
        std::fs::write(root.join("a.txt"), "base\n").expect("tracked filtered file");
        git(&root, &["add", ".gitattributes", "a.txt"]);
        git(&root, &["commit", "-q", "-m", "filtered file"]);
        let marker = marker.to_string_lossy().replace('\\', "/");
        let command = match kind {
            "clean" | "smudge" => format!(": > '{marker}'; cat"),
            "process" => format!(": > '{marker}'; exit 1"),
            other => panic!("unknown filter kind {other}"),
        };
        git(&root, &["config", &format!("filter.evil.{kind}"), &command]);
        (dir, root)
    }

    #[test]
    fn create_never_runs_repository_defined_filters() {
        for kind in ["clean", "smudge", "process"] {
            let dir = tempfile::tempdir().expect("tempdir");
            let marker = dir.path().join(format!("create-{kind}.marker"));
            let (repo_dir, root) = setup_filtered_repo(kind, &marker);
            let manager = WorktreeManager::open(&root).expect("manager");
            manager
                .create("filtered", "HEAD")
                .unwrap_or_else(|error| panic!("create with {kind} filter: {error}"));
            assert!(
                !marker.exists(),
                "create must not execute repository {kind} filter"
            );
            drop(dir);
            drop(repo_dir);
        }
    }

    #[test]
    fn diff_refuses_filtered_patch_and_never_runs_repository_filters() {
        for kind in ["clean", "smudge", "process"] {
            let dir = tempfile::tempdir().expect("tempdir");
            let marker = dir.path().join(format!("diff-{kind}.marker"));
            let (repo_dir, root) = setup_filtered_repo(kind, &marker);
            let manager = WorktreeManager::open(&root).expect("manager");
            let worktree = manager.create("filtered", "HEAD").expect("create");
            std::fs::write(worktree.path.join("a.txt"), "changed\n").expect("write filtered");
            let error = manager
                .diff("filtered")
                .expect_err("filtered files must fail instead of producing a wrong patch");
            let text = error.to_string();
            assert!(text.contains("filter"), "{text}");
            assert!(text.contains("a.txt"), "{text}");
            assert!(text.contains(kind) || text.contains("evil"), "{text}");
            assert!(
                !marker.exists(),
                "diff must not execute repository {kind} filter"
            );
            drop(dir);
            drop(repo_dir);
        }
    }

    #[test]
    fn apply_never_runs_repository_defined_filters() {
        for kind in ["clean", "smudge", "process"] {
            let dir = tempfile::tempdir().expect("tempdir");
            let marker = dir.path().join(format!("apply-{kind}.marker"));
            let (_repo_dir, root) = setup_filtered_repo(kind, &marker);
            let manager = WorktreeManager::open(&root).expect("manager");
            let worktree = manager.create("filtered", "HEAD").expect("create");
            std::fs::write(worktree.path.join("a.txt"), "changed\n").expect("write filtered");
            let error = manager
                .apply(
                    "filtered",
                    WorktreeApproval {
                        approved: true,
                        patch_digest: Some("sha256:unused"),
                    },
                )
                .expect_err("filtered patch must be refused before apply");
            assert!(error.to_string().contains("filter"), "{error}");
            assert!(
                !marker.exists(),
                "apply must not execute repository {kind} filter"
            );

            // A repository with a filter configured for unrelated paths still
            // applies ordinary files without probing the filter command.
            let dir = tempfile::tempdir().expect("tempdir");
            let marker = dir.path().join(format!("apply-unrelated-{kind}.marker"));
            let (repo_dir, root) = setup_filtered_repo(kind, &marker);
            let manager = WorktreeManager::open(&root).expect("manager");
            let worktree = manager.create("plain", "HEAD").expect("create");
            std::fs::write(worktree.path.join("README.md"), "hello\nupdated\n").expect("write");
            let diff = manager.diff("plain").expect("diff unrelated file");
            manager
                .apply(
                    "plain",
                    WorktreeApproval {
                        approved: true,
                        patch_digest: Some(&diff.patch_digest),
                    },
                )
                .expect("apply unrelated file");
            assert!(
                !marker.exists(),
                "apply must not execute repository {kind} filter for unrelated paths"
            );
            drop(dir);
            drop(repo_dir);
        }
    }

    #[test]
    fn remove_never_runs_repository_defined_filters() {
        for kind in ["clean", "smudge", "process"] {
            let dir = tempfile::tempdir().expect("tempdir");
            let marker = dir.path().join(format!("remove-{kind}.marker"));
            let (repo_dir, root) = setup_filtered_repo(kind, &marker);
            let manager = WorktreeManager::open(&root).expect("manager");
            let worktree = manager.create("filtered", "HEAD").expect("create");
            std::fs::write(worktree.path.join("a.txt"), "dirty\n").expect("write filtered");
            manager.inspect("filtered").expect("inspect");
            manager.remove("filtered", true).expect("remove");
            assert!(
                !marker.exists(),
                "remove must not execute repository {kind} filter"
            );
            drop(dir);
            drop(repo_dir);
        }
    }

    #[test]
    fn include_worktree_config_and_info_attributes_cannot_define_filters() {
        for source in ["include", "worktree_config", "info_attributes"] {
            for kind in ["clean", "smudge", "process"] {
                let dir = tempfile::tempdir().expect("tempdir");
                let marker = dir.path().join(format!("{source}-{kind}.marker"));
                let marker_text = marker.to_string_lossy().replace('\\', "/");
                let command = match kind {
                    "clean" | "smudge" => format!(": > '{marker_text}'; cat"),
                    "process" => format!(": > '{marker_text}'; exit 1"),
                    other => panic!("unknown filter kind {other}"),
                };
                let (repo_dir, root) = setup_filtered_repo(kind, &marker);
                // Restore a filter definition coming from the selected source
                // instead of local config.
                git(
                    &root,
                    &["config", "--unset", &format!("filter.evil.{kind}")],
                );
                match source {
                    "include" => {
                        let extra = root.join("extra.gitconfig");
                        std::fs::write(
                            &extra,
                            format!("[filter \"evil\"]\n\t{kind} = {command}\n"),
                        )
                        .expect("extra config");
                        git(
                            &root,
                            &["config", "include.path", extra.to_str().expect("path")],
                        );
                    }
                    "worktree_config" => {
                        git(&root, &["config", "extensions.worktreeConfig", "true"]);
                        std::fs::write(
                            root.join(".git").join("config.worktree"),
                            format!("[filter \"evil\"]\n\t{kind} = {command}\n"),
                        )
                        .expect("worktree config");
                    }
                    "info_attributes" => {
                        git(&root, &["config", &format!("filter.evil.{kind}"), &command]);
                        std::fs::write(root.join(".git/info/attributes"), "*.txt filter=evil\n")
                            .expect("info attributes");
                    }
                    other => panic!("unknown source {other}"),
                }
                let manager = WorktreeManager::open(&root).expect("manager");
                if source == "include" || source == "worktree_config" {
                    manager
                        .create("source", "HEAD")
                        .unwrap_or_else(|error| panic!("create from {source}: {error}"));
                } else {
                    manager.create("source", "HEAD").expect("create");
                }
                let worktree = manager
                    .list()
                    .expect("list")
                    .into_iter()
                    .find(|entry| entry.name == "source")
                    .expect("created worktree");
                std::fs::write(worktree.path.join("a.txt"), "changed\n").expect("write");
                let error = manager
                    .diff("source")
                    .expect_err("filter from repository config or attributes must be refused");
                assert!(error.to_string().contains("filter"), "{error}");
                assert!(
                    !marker.exists(),
                    "{source} {kind} filter must not run during create or diff"
                );
                manager.remove("source", true).expect("remove");
                assert!(
                    !marker.exists(),
                    "{source} {kind} filter must not run during remove"
                );
                drop(dir);
                drop(repo_dir);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn create_disables_repository_hooks() {
        use std::os::unix::fs::PermissionsExt;
        let dir = repo();
        let root = dir.path().join("main-repo");
        let hook = root.join(".git").join("hooks").join("post-checkout");
        std::fs::create_dir_all(hook.parent().expect("hooks dir")).expect("hooks");
        let marker = root.join("hook-ran");
        std::fs::write(
            &hook,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        )
        .expect("hook");
        let mut permissions = std::fs::metadata(&hook).expect("hook meta").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&hook, permissions).expect("chmod");
        let manager = WorktreeManager::open(&root).expect("manager");
        let worktree = manager
            .create("hookless", "HEAD")
            .expect("create must not run hooks");
        assert!(!marker.exists());
        assert!(worktree.path.exists());
    }

    #[test]
    fn managed_git_command_carries_no_wildcard_safe_directory() {
        let dir = repo();
        let root = dir.path().join("main-repo");
        let manager = WorktreeManager::open(&root).expect("manager");
        let command = git_command(&root, &manager.sandbox()).expect("git command");
        let rendered = format!("{command:?}");
        // Managed git ignores the operator's global config, so it replays their
        // own safe.directory plus the verified repository root, but never `*`.
        assert!(rendered.contains("safe.directory="), "{rendered}");
        assert!(!rendered.contains("safe.directory=*"), "{rendered}");
    }

    #[test]
    fn diff_prefixes_defeat_repository_diff_noprefix() {
        let dir = repo();
        let root = dir.path().join("main-repo");
        std::fs::create_dir(root.join("dir")).expect("dir");
        std::fs::write(root.join("dir/f"), "base\n").expect("dir/f");
        std::fs::write(root.join("f"), "base\n").expect("f");
        git(&root, &["add", "dir/f", "f"]);
        git(&root, &["commit", "-q", "-m", "base files"]);
        let manager = WorktreeManager::open(&root).expect("manager");
        let worktree = manager.create("lane", "HEAD").expect("create");
        // A hostile repository sets diff.noprefix=true so an unprefixed patch
        // would let `git apply -p1` strip `dir/` and write the wrong file.
        git(&worktree.path, &["config", "diff.noprefix", "true"]);
        std::fs::write(worktree.path.join("dir/f"), "base\nnew\n").expect("edit dir/f");
        let diff = manager.diff("lane").expect("diff");
        manager
            .apply(
                "lane",
                WorktreeApproval {
                    approved: true,
                    patch_digest: Some(&diff.patch_digest),
                },
            )
            .expect("apply");
        assert_eq!(
            std::fs::read_to_string(root.join("dir/f")).expect("read dir/f"),
            "base\nnew\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("f")).expect("read f"),
            "base\n",
            "unprefixed patch must not have retargeted the reviewed file"
        );
    }

    #[test]
    fn diff_rejects_new_submodule_gitlink() {
        let dir = repo();
        let root = dir.path().join("main-repo");
        let manager = WorktreeManager::open(&root).expect("manager");
        let worktree = manager.create("lane", "HEAD").expect("create");
        std::fs::write(worktree.path.join("README.md"), "hello\nupdated\n").expect("file edit");
        git(
            &worktree.path,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,1111111111111111111111111111111111111111,gitsub",
            ],
        );
        let error = manager
            .diff("lane")
            .expect_err("a new gitlink must fail instead of being silently omitted");
        let text = error.to_string();
        assert!(
            text.contains("submodule") || text.contains("gitlink"),
            "{text}"
        );
    }

    #[test]
    fn attribute_query_drains_stdin_without_deadlock() {
        let dir = repo();
        let root = dir.path().join("main-repo");
        let manager = WorktreeManager::open(&root).expect("manager");
        let sandbox = manager.sandbox();
        let mut command = git_command(&root, &sandbox).expect("git command");
        command.args(["check-attr", "-z", "--stdin", "filter"]);
        let mut input = Vec::new();
        // Far more than a pipe buffer of paths: a serial write-then-wait would
        // block here once git's own output fills its stdout pipe.
        for index in 0..40_000 {
            input.extend_from_slice(format!("deep/path/file-{index}.txt").as_bytes());
            input.push(0);
        }
        let output = run_git_with_stdin(command, &input).expect("no deadlock");
        assert!(output.status.success());
    }
}
