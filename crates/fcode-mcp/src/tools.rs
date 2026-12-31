// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Repository-facing MCP tool contracts and their synchronous handlers.
//!
//! Every handler runs behind [`fcode_tools::Policy`]; paths are resolved with
//! the AppContainer-safe fallback before any filesystem call. Handle logic is
//! deliberately synchronous so it can be unit-tested without an MCP transport.

use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fcode_tools::{
    Access, EditOp, HashAnchor, Policy, SearchEngine, apply_edits, read_anchored, resolve_path,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::McpServerError;

/// Name of the anchored read tool.
pub const READ_TOOL: &str = "fcode_read";
/// Name of the anchored edit tool.
pub const EDIT_TOOL: &str = "fcode_edit";
/// Name of the repository search tool.
pub const SEARCH_TOOL: &str = "fcode_search";
/// Name of the policy inspection tool.
pub const POLICY_TOOL: &str = "fcode_policy_check";
/// Name of the deferred-tool search meta-tool.
pub const TOOL_SEARCH: &str = "fcode_tool_search";
/// Name of the deferred worktree creation tool.
pub const WORKTREE_CREATE_TOOL: &str = "fcode_worktree_create";
/// Name of the deferred worktree listing tool.
pub const WORKTREE_LIST_TOOL: &str = "fcode_worktree_list";
/// Name of the deferred worktree removal tool.
pub const WORKTREE_REMOVE_TOOL: &str = "fcode_worktree_remove";

/// Arguments accepted by [`READ_TOOL`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReadInput {
    /// Workspace-relative or absolute path to read.
    pub path: String,
    /// First 1-based line to return, inclusive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u32>,
    /// Last 1-based line to return, inclusive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
}

/// One anchored edit instruction.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct EditInput {
    /// Anchor line number from a `fcode_read` result.
    pub line: u32,
    /// Four-character line hash from a `fcode_read` result.
    pub hash: String,
    /// `replace` (default), `delete`, or `insert_after`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Replacement or inserted text. May contain newlines; empty deletes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Arguments accepted by [`EDIT_TOOL`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct EditArgs {
    /// Workspace-relative or absolute path to edit.
    pub path: String,
    /// Anchored operations applied atomically.
    pub edits: Vec<EditInput>,
}

/// Arguments accepted by [`SEARCH_TOOL`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SearchInput {
    /// Fuzzy query matched against paths and file contents.
    pub query: String,
    /// Result cap, clamped to the engine maximum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// Arguments accepted by [`POLICY_TOOL`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PolicyInput {
    /// Path to authorize against the workspace root.
    pub path: String,
    /// `read` (default) or `write`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
}

/// Arguments accepted by [`TOOL_SEARCH`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ToolSearchInput {
    /// Words matched against deferred tool names and descriptions.
    pub query: String,
    /// Result cap, 1..=20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// Arguments accepted by [`WORKTREE_CREATE_TOOL`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct WorktreeCreateInput {
    /// Short worktree name; becomes the `fcode/<name>` branch.
    pub name: String,
    /// Git revision to branch from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

/// Arguments accepted by [`WORKTREE_LIST_TOOL`].
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct WorktreeListInput {}

/// Arguments accepted by [`WORKTREE_REMOVE_TOOL`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct WorktreeRemoveInput {
    /// Short worktree name.
    pub name: String,
    /// Remove even with local modifications. Defaults to false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
}

/// One search hit for a deferred tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSearchHit {
    /// MCP tool name.
    pub name: String,
    /// One-line description.
    pub description: String,
    /// Locked schema hash.
    pub schema_sha256: String,
    /// Relevance score.
    pub score: usize,
}

/// Result of [`TOOL_SEARCH`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSearchOutput {
    /// Matching deferred tools, best first.
    pub tools: Vec<ToolSearchHit>,
    /// Number of unlocked deferred tools after this search.
    pub unlocked: usize,
}

/// One worktree in a tool result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeOutput {
    /// Short name.
    pub name: String,
    /// Absolute path.
    pub path: PathBuf,
    /// Branch.
    pub branch: String,
}

/// Result of [`WORKTREE_LIST_TOOL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeListOutput {
    /// Managed worktrees.
    pub worktrees: Vec<WorktreeOutput>,
    /// Count of `worktrees`.
    pub count: usize,
}

/// Catalog entry used by deferred tool search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCatalogEntry {
    /// MCP tool name.
    pub name: &'static str,
    /// Description.
    pub description: &'static str,
    /// Exposure class.
    pub kind: ToolKind,
    /// Schema hash from the lock file.
    pub schema_sha256: String,
}

/// One rendered line with its edit anchor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnchoredLine {
    /// 1-based line number.
    pub line: u32,
    /// Four-character SHA-256 prefix.
    pub hash: String,
    /// Line text.
    pub text: String,
}

/// Result of [`READ_TOOL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadOutput {
    /// Resolved absolute path.
    pub path: PathBuf,
    /// Total line count of the file.
    pub total_lines: usize,
    /// Requested window.
    pub lines: Vec<AnchoredLine>,
    /// Whether a range was applied.
    pub ranged: bool,
}

/// Result of [`EDIT_TOOL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditOutput {
    /// Edited path.
    pub path: PathBuf,
    /// Lines before the batch.
    pub lines_before: usize,
    /// Lines after the batch.
    pub lines_after: usize,
    /// Number of applied operations.
    pub applied: usize,
}

/// Result of [`SEARCH_TOOL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchOutput {
    /// Matching files and lines.
    pub hits: Vec<fcode_tools::SearchHit>,
    /// Convenience count of `hits`.
    pub count: usize,
}

/// Result of [`POLICY_TOOL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyOutput {
    /// Whether the path is allowed.
    pub allowed: bool,
    /// Resolved path when allowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<PathBuf>,
    /// Denial reason when rejected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Tool kind used by the deferred-search registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    /// The tool is always advertised.
    Core,
    /// The tool is only advertised after a search unlocks it.
    Deferred,
}

impl ToolKind {
    /// Whether the tool starts hidden.
    #[must_use]
    pub const fn is_deferred(self) -> bool {
        matches!(self, Self::Deferred)
    }
}

/// Everything the MCP server needs for one tool.
#[derive(Clone)]
pub struct ToolSpec {
    /// Stable MCP tool name.
    pub name: &'static str,
    /// One-line description rendered in `tools/list`.
    pub description: &'static str,
    /// JSON Schema object for the arguments.
    pub schema: Arc<Map<String, Value>>,
    /// Read-only annotation.
    pub read_only: bool,
    /// Exposure class.
    pub kind: ToolKind,
    /// Handler invoked after argument deserialization.
    pub handler: fn(&ToolContext, Value) -> Result<Value, McpServerError>,
}

impl std::fmt::Debug for ToolSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolSpec")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// Per-path edit serialization shared by every clone of a server.
///
/// `apply_edits` is atomic per call, but two concurrent calls can still both
/// observe the same pre-edit snapshot and overwrite each other. Holding one
/// lock from the read through the atomic write makes the hash-anchor check and
/// the replacement one transaction per path.
#[derive(Debug, Default)]
pub struct EditLocks {
    inner: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
}

impl EditLocks {
    fn for_path(&self, path: &Path) -> Arc<Mutex<()>> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(inner.entry(path.to_path_buf()).or_default())
    }
}

/// Shared, immutable state passed to handlers.
#[derive(Debug, Clone)]
pub struct ToolContext {
    /// Workspace gate.
    pub policy: Arc<Policy>,
    /// Per-path edit locks.
    pub edits: Arc<EditLocks>,
    /// Deferred-tool catalog, populated by the server after registration.
    pub catalog: Arc<Vec<ToolCatalogEntry>>,
    /// Deferred tools unlocked during this session.
    pub unlocked: Arc<Mutex<std::collections::HashSet<&'static str>>>,
    /// Whether mutating tools may run. Mirrors the policy write gate for tools
    /// such as worktrees that operate outside the workspace policy root.
    pub write_enabled: bool,
}

impl ToolContext {
    /// Create a context for a workspace root.
    ///
    /// # Errors
    ///
    /// Returns a tool error when the root cannot be canonicalized.
    pub fn new(root: impl AsRef<std::path::Path>, write: bool) -> Result<Self, McpServerError> {
        let policy = Policy::new(root)?.with_write(write);
        Ok(Self {
            policy: Arc::new(policy),
            edits: Arc::new(EditLocks::default()),
            catalog: Arc::new(Vec::new()),
            unlocked: Arc::new(Mutex::new(std::collections::HashSet::new())),
            write_enabled: write,
        })
    }

    /// Attach the catalog and unlock state used by the meta-tools.
    #[must_use]
    pub fn with_catalog(
        mut self,
        catalog: Vec<ToolCatalogEntry>,
        unlocked: Arc<Mutex<std::collections::HashSet<&'static str>>>,
    ) -> Self {
        self.catalog = Arc::new(catalog);
        self.unlocked = unlocked;
        self
    }

    fn authorize(&self, path: &str, access: Access) -> Result<PathBuf, McpServerError> {
        if path.trim().is_empty() {
            return Err(McpServerError::InvalidArguments {
                tool: "fcode",
                message: "path must not be empty".to_string(),
            });
        }
        // Resolve relative paths against the workspace root before the policy
        // gate so callers never depend on the daemon process CWD.
        let candidate = PathBuf::from(path);
        let candidate = if candidate.is_absolute() {
            candidate
        } else {
            self.policy.root().join(candidate)
        };
        Ok(self.policy.authorize_path(candidate, access)?)
    }
}

/// Build the JSON Schema object for an argument type.
fn schema_of<T: JsonSchema>() -> Arc<Map<String, Value>> {
    let value = serde_json::to_value(schemars::schema_for!(T))
        .expect("schemars schemas always serialize to JSON");
    let object = value
        .as_object()
        .cloned()
        .expect("schemars root schema is always a JSON object");
    Arc::new(object)
}

fn parse<T: serde::de::DeserializeOwned>(
    tool: &'static str,
    arguments: Value,
) -> Result<T, McpServerError> {
    let arguments = match arguments {
        Value::Null => Value::Object(Map::new()),
        other => other,
    };
    serde_json::from_value(arguments).map_err(|error| McpServerError::InvalidArguments {
        tool,
        message: error.to_string(),
    })
}

fn to_value<T: Serialize>(tool: &'static str, value: T) -> Result<Value, McpServerError> {
    serde_json::to_value(value).map_err(|error| McpServerError::InvalidArguments {
        tool,
        message: format!("result serialization failed: {error}"),
    })
}

fn read_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let input: ReadInput = parse(READ_TOOL, arguments)?;
    let path = context.authorize(&input.path, Access::Read)?;
    let file = read_anchored(&path)?;
    let total_lines = file.len();
    let start = input.start_line.unwrap_or(1).max(1);
    let end = input.end_line.unwrap_or(u32::MAX).max(start);
    let mut lines = Vec::new();
    for line in start..=end.min(u32::try_from(total_lines).unwrap_or(u32::MAX)) {
        if let (Some(anchor), Some(text)) = (file.anchor(line), file.line(line)) {
            lines.push(AnchoredLine {
                line,
                hash: anchor.hash,
                text: text.to_string(),
            });
        }
    }
    to_value(
        READ_TOOL,
        ReadOutput {
            path,
            total_lines,
            ranged: input.start_line.is_some() || input.end_line.is_some(),
            lines,
        },
    )
}

fn edit_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let input: EditArgs = parse(EDIT_TOOL, arguments)?;
    if input.edits.is_empty() {
        return Err(McpServerError::InvalidArguments {
            tool: EDIT_TOOL,
            message: "at least one edit is required".to_string(),
        });
    }
    let path = context.authorize(&input.path, Access::Write)?;
    let mut edits = Vec::with_capacity(input.edits.len());
    for edit in input.edits {
        let anchor = HashAnchor::new(edit.line, edit.hash)?;
        let mode = edit.mode.as_deref().unwrap_or("replace");
        let op = match mode {
            "replace" => EditOp::Replace {
                anchor,
                text: edit.text.unwrap_or_default(),
            },
            "delete" => EditOp::Delete { anchor },
            "insert_after" | "insert" => EditOp::InsertAfter {
                anchor,
                text: edit.text.unwrap_or_default(),
            },
            other => {
                return Err(McpServerError::InvalidArguments {
                    tool: EDIT_TOOL,
                    message: format!("unknown edit mode `{other}`"),
                });
            }
        };
        edits.push(op);
    }
    let lock = context.edits.for_path(&path);
    let _guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let receipt = apply_edits(&path, &edits)?;
    to_value(
        EDIT_TOOL,
        EditOutput {
            path: receipt.path,
            lines_before: receipt.lines_before,
            lines_after: receipt.lines_after,
            applied: receipt.applied,
        },
    )
}

fn search_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let input: SearchInput = parse(SEARCH_TOOL, arguments)?;
    let mut engine = SearchEngine::new(context.policy.root().to_path_buf())
        .with_policy(Arc::clone(&context.policy));
    if let Some(limit) = input.limit {
        engine = engine.with_limit(limit);
    }
    let hits = engine.search(&input.query)?;
    let count = hits.len();
    to_value(SEARCH_TOOL, SearchOutput { hits, count })
}

fn policy_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let input: PolicyInput = parse(POLICY_TOOL, arguments)?;
    let access = match input.access.as_deref().unwrap_or("read") {
        "read" => Access::Read,
        "write" => Access::Write,
        other => {
            return Err(McpServerError::InvalidArguments {
                tool: POLICY_TOOL,
                message: format!("unknown access `{other}`"),
            });
        }
    };
    let candidate = PathBuf::from(&input.path);
    let candidate = if candidate.is_absolute() {
        candidate
    } else {
        context.policy.root().join(candidate)
    };
    match context.policy.authorize_path(&candidate, access) {
        Ok(resolved) => to_value(
            POLICY_TOOL,
            PolicyOutput {
                allowed: true,
                resolved: Some(resolved),
                reason: None,
            },
        ),
        Err(fcode_tools::ToolsError::PolicyDenied(reason)) => to_value(
            POLICY_TOOL,
            PolicyOutput {
                allowed: false,
                resolved: None,
                reason: Some(reason),
            },
        ),
        Err(error) => {
            // Unresolvable paths are reported as a denied policy result, not an
            // internal error: the caller can fix the path and retry.
            let resolved = resolve_path(&candidate).ok();
            to_value(
                POLICY_TOOL,
                PolicyOutput {
                    allowed: false,
                    resolved,
                    reason: Some(error.to_string()),
                },
            )
        }
    }
}

fn tool_search_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let input: ToolSearchInput = parse(TOOL_SEARCH, arguments)?;
    let terms: Vec<String> = input
        .query
        .split_whitespace()
        .map(|term| term.to_ascii_lowercase())
        .filter(|term| !term.is_empty())
        .collect();
    if terms.is_empty() {
        return Err(McpServerError::InvalidArguments {
            tool: TOOL_SEARCH,
            message: "query must contain at least one word".to_string(),
        });
    }
    let limit = input.limit.unwrap_or(5).clamp(1, 20);
    let mut hits = Vec::new();
    for entry in context
        .catalog
        .iter()
        .filter(|entry| entry.kind.is_deferred())
    {
        let name = entry.name.to_ascii_lowercase();
        let description = entry.description.to_ascii_lowercase();
        let mut score = 0;
        let mut all_terms = true;
        for term in &terms {
            let name_hit = name.contains(term);
            let description_hit = description.contains(term);
            if !name_hit && !description_hit {
                all_terms = false;
                break;
            }
            score += if name_hit { 3 } else { 0 };
            score += if description_hit { 1 } else { 0 };
        }
        if !all_terms {
            continue;
        }
        hits.push(ToolSearchHit {
            name: entry.name.to_string(),
            description: entry.description.to_string(),
            schema_sha256: entry.schema_sha256.clone(),
            score,
        });
    }
    hits.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.name.cmp(&right.name))
    });
    hits.truncate(limit);
    {
        let mut unlocked = context
            .unlocked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for hit in &hits {
            if let Some(entry) = context.catalog.iter().find(|entry| entry.name == hit.name) {
                unlocked.insert(entry.name);
            }
        }
    }
    let unlocked = context
        .unlocked
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .len();
    to_value(
        TOOL_SEARCH,
        ToolSearchOutput {
            tools: hits,
            unlocked,
        },
    )
}

fn validate_worktree_name(name: &str) -> Result<(), McpServerError> {
    let valid = !name.is_empty()
        && name.len() <= 96
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(McpServerError::InvalidArguments {
            tool: WORKTREE_CREATE_TOOL,
            message: "worktree names use 1..=96 ASCII alphanumerics, `-`, `_`, or `.`".to_string(),
        })
    }
}

fn validate_rev(base: &str) -> Result<(), McpServerError> {
    let valid = !base.is_empty()
        && !base.starts_with('-')
        && !base.contains("..")
        && base
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '/'));
    if valid {
        Ok(())
    } else {
        Err(McpServerError::InvalidArguments {
            tool: WORKTREE_CREATE_TOOL,
            message: "base must be a plain git revision without option syntax".to_string(),
        })
    }
}

fn require_write(context: &ToolContext, tool: &'static str) -> Result<(), McpServerError> {
    if context.write_enabled {
        Ok(())
    } else {
        Err(McpServerError::InvalidArguments {
            tool,
            message: "writes are disabled on this server".to_string(),
        })
    }
}

fn worktree_create_handler(
    context: &ToolContext,
    arguments: Value,
) -> Result<Value, McpServerError> {
    require_write(context, WORKTREE_CREATE_TOOL)?;
    let input: WorktreeCreateInput = parse(WORKTREE_CREATE_TOOL, arguments)?;
    validate_worktree_name(&input.name)?;
    let base = input.base.as_deref().unwrap_or("HEAD");
    validate_rev(base)?;
    let manager = fcode_tools::WorktreeManager::open(context.policy.root())?;
    let worktree = manager.create(&input.name, base)?;
    to_value(
        WORKTREE_CREATE_TOOL,
        WorktreeOutput {
            name: worktree.name,
            path: worktree.path,
            branch: worktree.branch,
        },
    )
}

fn worktree_list_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let _: Value = parse(WORKTREE_LIST_TOOL, arguments)?;
    let manager = fcode_tools::WorktreeManager::open(context.policy.root())?;
    let worktrees: Vec<WorktreeOutput> = manager
        .list()?
        .into_iter()
        .map(|worktree| WorktreeOutput {
            name: worktree.name,
            path: worktree.path,
            branch: worktree.branch,
        })
        .collect();
    let count = worktrees.len();
    to_value(WORKTREE_LIST_TOOL, WorktreeListOutput { worktrees, count })
}

fn worktree_remove_handler(
    context: &ToolContext,
    arguments: Value,
) -> Result<Value, McpServerError> {
    require_write(context, WORKTREE_REMOVE_TOOL)?;
    let input: WorktreeRemoveInput = parse(WORKTREE_REMOVE_TOOL, arguments)?;
    validate_worktree_name(&input.name)?;
    let manager = fcode_tools::WorktreeManager::open(context.policy.root())?;
    manager.remove(&input.name, input.force.unwrap_or(false))?;
    to_value(
        WORKTREE_REMOVE_TOOL,
        serde_json::json!({"removed": input.name}),
    )
}

/// All tools implemented by this server.
#[must_use]
pub fn tool_specs() -> Vec<ToolSpec> {
    let mut specs = vec![
        ToolSpec {
            name: READ_TOOL,
            description: "Read a UTF-8 file as LINE#HASH anchored lines.",
            schema: schema_of::<ReadInput>(),
            read_only: true,
            kind: ToolKind::Core,
            handler: read_handler,
        },
        ToolSpec {
            name: EDIT_TOOL,
            description: "Apply atomic hash-anchored edits to a UTF-8 file.",
            schema: schema_of::<EditArgs>(),
            read_only: false,
            kind: ToolKind::Core,
            handler: edit_handler,
        },
        ToolSpec {
            name: SEARCH_TOOL,
            description: "Fuzzy-search git-ignored-aware repository files.",
            schema: schema_of::<SearchInput>(),
            read_only: true,
            kind: ToolKind::Core,
            handler: search_handler,
        },
        ToolSpec {
            name: POLICY_TOOL,
            description: "Check whether a path is inside the workspace policy.",
            schema: schema_of::<PolicyInput>(),
            read_only: true,
            kind: ToolKind::Core,
            handler: policy_handler,
        },
        ToolSpec {
            name: TOOL_SEARCH,
            description: "Search and unlock deferred tools by name or description.",
            schema: schema_of::<ToolSearchInput>(),
            read_only: true,
            kind: ToolKind::Core,
            handler: tool_search_handler,
        },
        ToolSpec {
            name: WORKTREE_CREATE_TOOL,
            description: "Create an isolated git worktree on an fcode/ branch.",
            schema: schema_of::<WorktreeCreateInput>(),
            read_only: false,
            kind: ToolKind::Deferred,
            handler: worktree_create_handler,
        },
        ToolSpec {
            name: WORKTREE_LIST_TOOL,
            description: "List managed git worktrees for this repository.",
            schema: schema_of::<WorktreeListInput>(),
            read_only: true,
            kind: ToolKind::Deferred,
            handler: worktree_list_handler,
        },
        ToolSpec {
            name: WORKTREE_REMOVE_TOOL,
            description: "Remove a managed git worktree and its branch.",
            schema: schema_of::<WorktreeRemoveInput>(),
            read_only: false,
            kind: ToolKind::Deferred,
            handler: worktree_remove_handler,
        },
    ];
    specs.extend(domain_specs());
    specs
}

/// Name of the read-only git status tool.
pub const GIT_STATUS_TOOL: &str = "fcode_git_status";
/// Name of the read-only git diff tool.
pub const GIT_DIFF_TOOL: &str = "fcode_git_diff";
/// Name of the workspace-local memory append tool.
pub const MEMORY_PUT_TOOL: &str = "fcode_memory_put";
/// Name of the workspace-local memory search tool.
pub const MEMORY_SEARCH_TOOL: &str = "fcode_memory_search";
/// Name of the guarded outbound web fetch tool.
pub const WEB_FETCH_TOOL: &str = "fcode_web_fetch";
/// Name of the read-only diagnostics tool.
pub const DIAGNOSTICS_TOOL: &str = "fcode_diagnostics";
/// Name of the embedded documentation/reference tool.
pub const DOCS_TOOL: &str = "fcode_docs";

/// Arguments accepted by [`GIT_STATUS_TOOL`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct GitStatusInput {}

/// Arguments accepted by [`GIT_DIFF_TOOL`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct GitDiffInput {
    /// Optional revision or revision range, for example `HEAD~1..HEAD`.
    #[serde(default)]
    pub revision: Option<String>,
}

/// Arguments accepted by [`MEMORY_PUT_TOOL`].
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MemoryPutInput {
    /// Memory layer: `working`, `episodic`, `semantic`, or `procedural`.
    #[serde(default = "default_layer")]
    pub layer: String,
    /// Content to remember.
    pub content: String,
}

fn default_layer() -> String {
    "semantic".to_string()
}

/// Arguments accepted by [`MEMORY_SEARCH_TOOL`].
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MemorySearchInput {
    /// Case-insensitive substring query.
    pub query: String,
    /// Maximum number of hits (1..=50).
    #[serde(default)]
    pub limit: Option<u32>,
    /// Search mode: `exact` (default) or `hybrid`.
    ///
    /// `hybrid` uses deterministic local trigram reranking over JSONL substring
    /// matches and scans JSONL records for paraphrase recall. It is fully
    /// offline and makes no remote network calls. In offline hybrid mode,
    /// recall is based on deterministic trigram/token overlap, so synonyms with
    /// zero surface overlap may require semantic or vector search.
    #[serde(default)]
    pub mode: Option<String>,
}

/// Arguments accepted by [`WEB_FETCH_TOOL`].
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WebFetchInput {
    /// Public HTTPS URL.
    pub url: String,
}

/// Arguments accepted by [`DIAGNOSTICS_TOOL`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct DiagnosticsInput {}

/// Arguments accepted by [`DOCS_TOOL`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct DocsInput {
    /// Topic to return (`providers`, `mcp`, `automations`, `plugins`,
    /// `swarm`, `telemetry`, `permissions`, `themes`, `shortcuts`, `cli`,
    /// `importer`, `artifacts`, or `all`).
    #[serde(default)]
    pub topic: Option<String>,
    /// Optional case-insensitive filter applied to the selected topic.
    #[serde(default)]
    pub query: Option<String>,
}

fn git_output(context: &ToolContext, arguments: &[&str]) -> Result<Value, McpServerError> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(context.policy.root())
        .args(arguments)
        .output()
        .map_err(|error| McpServerError::Handler(format!("git failed to start: {error}")))?;
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.status.success() {
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    if text.len() > 64 * 1024 {
        text.truncate(64 * 1024);
        text.push_str("\n… output truncated");
    }
    Ok(serde_json::json!({
        "ok": output.status.success(),
        "exit": output.status.code().unwrap_or(-1),
        "output": text,
    }))
}

fn git_status_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let _: GitStatusInput = parse(GIT_STATUS_TOOL, arguments)?;
    git_output(context, &["status", "--short", "--branch"])
}

fn git_diff_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let input: GitDiffInput = parse(GIT_DIFF_TOOL, arguments)?;
    let revision = input.revision.unwrap_or_else(|| "HEAD".to_string());
    if revision.len() > 120
        || !revision
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '~' | '^' | '/' | '-'))
    {
        return Err(McpServerError::Handler(
            "revision contains unsupported characters".to_string(),
        ));
    }
    git_output(
        context,
        &["diff", "--no-color", "--stat", "--patch", &revision],
    )
}

fn memory_path(root: &Path) -> PathBuf {
    root.join(".fcode").join("memory.jsonl")
}

fn memory_put_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    require_write(context, MEMORY_PUT_TOOL)?;
    let input: MemoryPutInput = parse(MEMORY_PUT_TOOL, arguments)?;
    if input.content.trim().is_empty() || input.content.len() > 32 * 1024 {
        return Err(McpServerError::Handler(
            "memory content must be 1..=32768 bytes".to_string(),
        ));
    }
    let layer = input.layer.to_ascii_lowercase();
    if !matches!(
        layer.as_str(),
        "working" | "episodic" | "semantic" | "procedural"
    ) {
        return Err(McpServerError::Handler(
            "layer must be working, episodic, semantic, or procedural".to_string(),
        ));
    }
    let root = context.policy.root();
    let path = memory_path(root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| McpServerError::Handler(format!("memory dir: {error}")))?;
    }
    let record = serde_json::json!({
        "layer": layer,
        "content": input.content,
        "at": jiff::Timestamp::now().as_second(),
    });
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|error| McpServerError::Handler(format!("memory open: {error}")))?;
    writeln!(
        file,
        "{}",
        serde_json::to_string(&record)
            .map_err(|error| { McpServerError::Handler(format!("memory encode: {error}")) })?
    )
    .map_err(|error| McpServerError::Handler(format!("memory write: {error}")))?;
    Ok(serde_json::json!({"stored": true, "layer": record["layer"], "path": ".fcode/memory.jsonl"}))
}

fn memory_search_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let input: MemorySearchInput = parse(MEMORY_SEARCH_TOOL, arguments)?;
    let raw_query = input.query.trim();
    if raw_query.is_empty() || raw_query.len() > 256 {
        return Err(McpServerError::Handler(
            "query must be 1..=256 bytes".to_string(),
        ));
    }
    let mode = input
        .mode
        .as_deref()
        .unwrap_or("exact")
        .trim()
        .to_ascii_lowercase();
    if !matches!(mode.as_str(), "" | "exact" | "hybrid" | "local") {
        return Err(McpServerError::Handler(format!(
            "unknown mode `{mode}` (expected exact or hybrid)"
        )));
    }
    let limit = input.limit.unwrap_or(10).clamp(1, 50) as usize;
    let path = memory_path(context.policy.root());
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let query_lower = raw_query.to_ascii_lowercase();
    let mut hits = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|record| {
            record["content"]
                .as_str()
                .is_some_and(|content| content.to_ascii_lowercase().contains(&query_lower))
        })
        .collect::<Vec<_>>();
    if matches!(mode.as_str(), "hybrid" | "local") {
        // Offline deterministic local reranking (character trigram cosine).
        // No remote network calls.
        fn normalize(input: &str) -> String {
            let mut out = String::with_capacity(input.len());
            let mut last_space = true;
            for ch in input.chars().flat_map(char::to_lowercase) {
                let mapped = if ch.is_alphanumeric() { ch } else { ' ' };
                if mapped == ' ' {
                    if !last_space {
                        out.push(' ');
                        last_space = true;
                    }
                } else {
                    out.push(mapped);
                    last_space = false;
                }
            }
            out.trim().to_string()
        }
        fn vectorize(input: &str) -> std::collections::BTreeMap<String, f64> {
            let normalized = normalize(input);
            let chars: Vec<char> = normalized.chars().collect();
            let mut counts: std::collections::BTreeMap<String, f64> =
                std::collections::BTreeMap::new();
            if chars.is_empty() {
                return counts;
            }
            if chars.len() < 3 {
                // For very short inputs, emit character bigrams/unigrams so short
                // queries can still produce a non-zero overlap signal.
                if chars.len() == 1 {
                    counts.insert(chars.into_iter().collect(), 1.0);
                } else {
                    counts.insert(chars.iter().collect(), 1.0);
                    for ch in &chars {
                        counts.insert(ch.to_string(), 0.5);
                    }
                }
                return counts;
            }
            for window in chars.windows(3) {
                let gram: String = window.iter().collect();
                *counts.entry(gram).or_insert(0.0) += 1.0;
            }
            for value in counts.values_mut() {
                *value = 1.0 + (*value).ln();
            }
            counts
        }
        fn token_vectorize(input: &str) -> std::collections::BTreeMap<String, f64> {
            let normalized = normalize(input);
            let mut counts: std::collections::BTreeMap<String, f64> =
                std::collections::BTreeMap::new();
            for token in normalized.split_whitespace() {
                if token.is_empty() {
                    continue;
                }
                *counts.entry(token.to_string()).or_insert(0.0) += 1.0;
            }
            for value in counts.values_mut() {
                *value = 1.0 + (*value).ln();
            }
            counts
        }
        fn cosine_map(
            left: &std::collections::BTreeMap<String, f64>,
            right: &std::collections::BTreeMap<String, f64>,
        ) -> f64 {
            if left.is_empty() || right.is_empty() {
                return 0.0;
            }
            let mut dot = 0.0_f64;
            let mut left_norm = 0.0_f64;
            let mut right_norm = 0.0_f64;
            for value in left.values() {
                left_norm += value * value;
            }
            for (key, value) in right {
                right_norm += value * value;
                if let Some(l) = left.get(key) {
                    dot += l * value;
                }
            }
            if left_norm <= f64::EPSILON || right_norm <= f64::EPSILON {
                return 0.0;
            }
            (dot / (left_norm.sqrt() * right_norm.sqrt())).clamp(0.0, 1.0)
        }
        fn score(query: &str, doc: &str) -> f64 {
            let trigram = cosine_map(&vectorize(query), &vectorize(doc));
            let token = cosine_map(&token_vectorize(query), &token_vectorize(doc));
            trigram.max(token)
        }
        // Always include nonlexical candidates for paraphrase recall, even when
        // substring matches exist. Scan all JSONL records and dedupe by content+metadata.
        let mut seen: std::collections::HashSet<String> = hits
            .iter()
            .map(|r| serde_json::to_string(r).unwrap_or_default())
            .collect();
        for line in text.lines() {
            if let Ok(record) = serde_json::from_str::<Value>(line) {
                let key = serde_json::to_string(&record).unwrap_or_default();
                if seen.insert(key) {
                    hits.push(record);
                }
            }
        }
        let mut scored: Vec<(f64, bool, Value)> = hits
            .into_iter()
            .map(|record| {
                let content = record["content"].as_str().unwrap_or_default();
                let lexical = content.to_ascii_lowercase().contains(&query_lower);
                (score(raw_query, content), lexical, record)
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.total_cmp(&a.0).then_with(|| {
                let a_content = a.2["content"].as_str().unwrap_or_default();
                let b_content = b.2["content"].as_str().unwrap_or_default();
                b_content.cmp(a_content)
            })
        });
        hits = scored
            .into_iter()
            .filter(|(s, lexical, _)| *lexical || *s > 0.0)
            .take(limit)
            .map(|(s, _lexical, mut record)| {
                if let Some(obj) = record.as_object_mut() {
                    obj.insert("rerank_score".to_string(), serde_json::json!(s));
                }
                record
            })
            .collect();
    } else {
        hits.truncate(limit);
    }
    Ok(
        serde_json::json!({"hits": hits, "count": hits.len(), "mode": if matches!(mode.as_str(), "hybrid" | "local") { "hybrid" } else { "exact" }}),
    )
}

fn validate_fetch_url(raw: &str) -> Result<(url::Url, String, u16), McpServerError> {
    let url = url::Url::parse(raw)
        .map_err(|error| McpServerError::Handler(format!("invalid URL: {error}")))?;
    if url.scheme() != "https" {
        return Err(McpServerError::Handler(
            "web fetch requires https".to_string(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(McpServerError::Handler(
            "URL must not contain credentials".to_string(),
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| McpServerError::Handler("URL has no host".to_string()))?
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    if matches!(
        host.as_str(),
        "localhost" | "metadata" | "instance-data" | "metadata.google.internal"
    ) || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(McpServerError::Handler(format!(
            "host `{host}` is not publicly routable"
        )));
    }
    let port = url.port_or_known_default().unwrap_or(443);
    Ok((url, host, port))
}

fn fetch_redirect_key(url: &url::Url) -> String {
    let mut normalized = url.clone();
    normalized.set_fragment(None);
    normalized.to_string()
}

fn web_fetch_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    const MAX_REDIRECTS: usize = 5;
    const OVERALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

    let _ = context;
    let input: WebFetchInput = parse(WEB_FETCH_TOOL, arguments)?;
    let (mut current_url, _, _) = validate_fetch_url(&input.url)?;
    let mut visited = std::collections::HashSet::new();
    visited.insert(fetch_redirect_key(&current_url));
    let deadline = std::time::Instant::now() + OVERALL_TIMEOUT;
    let mut redirects = 0usize;

    let (response, final_url) = loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(McpServerError::Handler(format!(
                "fetch timed out after {}s",
                OVERALL_TIMEOUT.as_secs()
            )));
        }
        let (url, host, port) = validate_fetch_url(current_url.as_str())?;
        let addresses = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|error| McpServerError::Handler(format!("DNS resolution failed: {error}")))?
            .map(|address| address.ip())
            .collect::<Vec<_>>();
        if addresses.is_empty() {
            return Err(McpServerError::Handler(
                "DNS returned no addresses".to_string(),
            ));
        }
        crate::ssrf::guard_resolved_addresses(&addresses)
            .map_err(|error| McpServerError::Handler(error.to_string()))?;
        let pinned = addresses[0];
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(remaining)
            // Pin the validated DNS answer so reqwest cannot re-resolve to a
            // loopback/private address between the guard and the connection.
            .resolve(&host, SocketAddr::new(pinned, port))
            .build()
            .map_err(|error| McpServerError::Handler(format!("HTTP client: {error}")))?;
        let response = client
            .get(url.clone())
            .header("accept", "text/html,application/json,text/plain;q=0.9")
            .send()
            .map_err(|error| McpServerError::Handler(format!("fetch failed: {error}")))?;
        let status = response.status();
        if status.is_redirection() {
            if redirects >= MAX_REDIRECTS {
                return Err(McpServerError::Handler(format!(
                    "fetch exceeded {MAX_REDIRECTS} redirects from {}",
                    input.url
                )));
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| {
                    McpServerError::Handler(format!(
                        "fetch returned redirect HTTP {} without Location header",
                        status.as_u16()
                    ))
                })?;
            let next_url = url.join(location).map_err(|error| {
                McpServerError::Handler(format!("invalid redirect Location `{location}`: {error}"))
            })?;
            let (validated, _, _) = validate_fetch_url(next_url.as_str())?;
            let key = fetch_redirect_key(&validated);
            if !visited.insert(key) {
                return Err(McpServerError::Handler(format!(
                    "fetch detected redirect loop at {validated}"
                )));
            }
            current_url = validated;
            redirects += 1;
            continue;
        }
        if !status.is_success() {
            return Err(McpServerError::Handler(format!(
                "fetch returned HTTP {}",
                status.as_u16()
            )));
        }
        break (response, url);
    };
    let status = response.status();
    use std::io::Read as _;
    let mut body = String::new();
    response
        .take(256 * 1024)
        .read_to_string(&mut body)
        .map_err(|error| McpServerError::Handler(format!("read body: {error}")))?;
    Ok(serde_json::json!({
        "status": status.as_u16(),
        "url": final_url.to_string(),
        "body": body,
        "truncated": body.len() >= 256 * 1024,
    }))
}

fn diagnostics_handler(context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let _: DiagnosticsInput = parse(DIAGNOSTICS_TOOL, arguments)?;
    let root = context.policy.root();
    let probe = |program: &str| {
        std::process::Command::new(program)
            .arg("--version")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string()
            })
    };
    Ok(serde_json::json!({
        "root": root,
        "git": root.join(".git").exists(),
        "cargo_manifest": root.join("Cargo.toml").exists(),
        "write_enabled": context.write_enabled,
        "read_only": !context.write_enabled,
        "cargo": probe("cargo"),
        "rustc": probe("rustc"),
        "git_version": probe("git"),
        "node": probe("node"),
        "pnpm": probe("pnpm"),
    }))
}

const DOCS_PROVIDERS: &str = r#"# Providers
Config: providers.toml in the config folder (`$XDG_CONFIG_HOME/fcode`, else `~/.config/fcode`; `%APPDATA%\fcode` on Windows) and optional workspace override.
Use `fcode providers list|add|remove|default|login|logout|doctor` or Desktop/TUI Settings.

Example providers.toml:
  [defaults]
  provider = "openai-compatible"
  model = "gpt-4.1-mini"

  [[providers]]
  name = "openai-compatible"
  wire = "openai-compatible" # openai-compatible | openai-responses | anthropic | gemini
  base_url = "https://api.example.com/v1"
  api_key_env = "MY_PROVIDER_API_KEY" # env var name only; never store secrets in files
  models = ["gpt-4.1-mini"]
  default = true

Notes:
- Provider/model routes are explicit (`provider/model`). No hidden fallback route changes.
- Custom/local providers are supported; keep credentials in environment variables.
- `fcode doctor` checks provider readiness, MCP config, and local dependencies."#;

const DOCS_MCP: &str = r#"# MCP
Config: mcp.json in the data folder (`$XDG_DATA_HOME/fcode`, else `~/.local/share/fcode`; `%LOCALAPPDATA%\fcode` on Windows) and project-scoped entries when selected.
TUI: `/mcp` opens MCP manager. CLI: `fcode mcp list|presets|add|remove|toggle|inspect|serve`.

Example mcp.json:
  {
    "servers": [
      {
        "name": "my-server",
        "command": "npx -y @modelcontextprotocol/server-example",
        "cwd": "/absolute/path/to/project", // optional stdio working directory
        "scope": "global",        // "global" or "project"
        "project": null,           // absolute project path when scope is "project"
        "enabled": true
      }
    ]
  }

Bundled zero-credential internal MCP presets (enabled by default unless explicitly disabled):
- fcode-filesystem, fcode-git, fcode-memory, fcode-web, fcode-diagnostics, fcode-docs
Toggle with `fcode mcp toggle <name>` or POST /api/v1/mcp/:name/toggle.
Internal presets do not require credentials and do not clutter workspace .fcode/."#;

const DOCS_AUTOMATIONS: &str = r#"# Automations
Config: schedules.json in the data folder (`$XDG_DATA_HOME/fcode`, else `~/.local/share/fcode`; `%LOCALAPPDATA%\fcode` on Windows), the same folder as the session journal.
TUI: `/automations` opens automation manager. CLI: `fcode automations list|add|remove|toggle|run`.

Schedule shape (JSON):
  {
    "id": "daily-review",
    "cron": "0 9 * * *",
    "prompt": "Review open changes and summarize risks.",
    "cwd": "/absolute/path/to/project",
    "model": "provider/model",
    "enabled": true
  }

Notes:
- `cron` uses standard 5-field cron. `cwd` must be an absolute project path.
- Automations run through the local fcode daemon and respect normal tool policy."#;

const DOCS_PLUGINS: &str = r#"# Plugins
Locations: plugins/ in the config folder (`$XDG_CONFIG_HOME/fcode`, else `~/.config/fcode`; `%APPDATA%\fcode` on Windows) and .fcode/plugins/ (workspace).
TUI: `/plugins`. CLI: `fcode plugins list|install|create|run|reload|enable|disable|inspect`.

Manifest: fcode-plugin.toml
  name = "my-plugin"          # lowercase [a-z0-9_-]
  version = "0.1.0"
  description = "What it does"
  capabilities = ["process"]   # process | files | network

  [[commands]]
  name = "status"
  description = "Show status"
  executable = "my-plugin-bin" # bare program name only
  args = ["--json"]

Install is pinned to a full 40-char git commit SHA:
  fcode plugins install https://github.com/org/repo.git --pin <40-char-sha>"#;

const DOCS_SWARM: &str = r#"# Swarm
Use swarm mode for parallel role-based work (planner/coder/tester/reviewer).
CLI: `fcode swarm --goal "..." --agents 4 --budget 20 --cwd .`
Desktop/TUI: select Swarm mode and provide a goal; monitor agents, budget, and events.

Config shape (conceptual):
  goal: string
  agents: number (bounded)
  budget: number (tool/step budget)
  model: provider/model
  cwd: absolute or workspace path

Notes:
- Swarm actions are policy-gated and observable in session/event streams.
- Use explicit goals and small budgets for reproducible runs."#;

const DOCS_TELEMETRY: &str = r#"# Telemetry
TUI: `/telemetry`. Desktop: Settings > Telemetry.
Config: settings.toml in the config folder (`$XDG_CONFIG_HOME/fcode`, else `~/.config/fcode`; `%APPDATA%\fcode` on Windows), telemetry section.

Example settings.toml fragment:
  [telemetry]
  enabled = false
  level = "minimal" # minimal | standard

Notes:
- Telemetry is opt-in/controlled by local settings.
- No secrets or provider credentials are included in telemetry payloads.
- Use `/telemetry` to inspect current state before enabling."#;

const DOCS_PERMISSIONS: &str = r#"# Permissions
fcode enforces local tool/path policy before command or file access.

Key rules:
- File tools are workspace-root constrained; paths outside workspace are denied.
- Shell/tool execution is policy-gated; read-only roles cannot perform mutating actions.
- MCP tool calls are visible/auditable in session streams.
- Sensitive config changes require explicit user action.

Relevant paths/commands:
- Config dir: `$XDG_CONFIG_HOME/fcode`, else `~/.config/fcode`; `%APPDATA%\fcode` on Windows
- Check policy decisions with `fcode_policy_check` (MCP) or run `fcode doctor`."#;

const DOCS_THEMES: &str = r#"# Themes
TUI: `/theme` cycles/selects themes. Desktop: Settings > Appearance.
Config: settings.toml in the config folder (`$XDG_CONFIG_HOME/fcode`, else `~/.config/fcode`; `%APPDATA%\fcode` on Windows).

Example settings.toml fragment:
  [ui]
  theme = "default"
  density = "comfortable"

Notes:
- Theme changes are local UI preferences and do not affect provider routing.
- Desktop supports Dark/Light appearance; TUI theme is independent."#;

const DOCS_SHORTCUTS: &str = r#"# Shortcuts
TUI slash commands:
  /help, /model, /new, /history, /mcp, /automations, /import, /theme,
  /compact, /telemetry, /update, /plugins, /export, /quit

Common CLI commands:
  fcode tui | fcode daemon | fcode run "<prompt>" | fcode doctor
  fcode notes <COMMAND> ... | fcode sessions
  fcode mcp list|add|remove|toggle|inspect
  fcode automations list|add|remove|toggle|run
  fcode providers list|connect|search|add|remove|keys|test

Desktop:
- Command palette / settings panels expose Models, MCP, Automations, Plugins, Import, Update, Telemetry."#;

const DOCS_CLI: &str = r#"# CLI
Primary commands:
  fcode                              # start the interactive TUI
  fcode <directory>                  # start the TUI in a workspace
  fcode tui                          # explicit TUI entry point
  fcode run <prompt>                 # run one real agent turn
  fcode swarm <goal>                 # orchestrate a plan/critic/worker swarm
  fcode daemon [OPTIONS]             # start the daemon (alias: serve)
  fcode acp [--protocol 1|2]         # start the ACP server with the real engine
  fcode mcp <COMMAND>                # manage MCP servers, native presets and bridges
  fcode models                       # show the strict model allowlist
  fcode providers [COMMAND]          # list, search, connect, local, keys, test, add, reload
  fcode sessions                     # list sessions
  fcode notes <COMMAND> ...          # manage session notes
  fcode memory <COMMAND>             # remember, search, list, inspect, prune
  fcode automations <COMMAND>        # list, plan, add, run, toggle, remove
  fcode schedule <COMMAND>           # alias for automations (add, list, remove, enable, disable)
  fcode skills <COMMAND>             # discover or install pinned skills
  fcode plugins <COMMAND>            # list, create, inspect, install, enable, disable, reload, run
  fcode commands <COMMAND>           # list and run plugin slash commands
  fcode usage [--json|--otlp]        # show local telemetry and usage summary or export OTLP
  fcode statusline [OPTIONS]         # render compact Clawd-grade companion statusline
  fcode connectors <COMMAND>         # show one-click connector templates
  fcode workspaces <COMMAND>         # recent, pinned, and remembered workspaces
  fcode tree                         # list fcode git worktrees
  fcode bench [--json]               # run reproducible local micro-benchmarks
  fcode doctor [--redact] [--fix]    # diagnose or repair credentials, daemon, and data dir
  fcode bug-report [--json]          # generate a PII-scrubbed GitHub issue draft
  fcode update [--check|--yes]       # check and verify GitHub Releases updates (alias: upgrade)
  --version, -h, --help

RUN OPTIONS:
  --cwd <PATH>            Workspace (default: current directory)
  --model <ROUTE>         Provider/model (default: FCODE_MODEL or first ready model)
  --max-steps <N>         Agent step budget per turn (4..512, default 64)
  --runtime-mode <mode>   approval-required, auto-accept-edits, auto, or full-access
  --json                  Machine-readable final object
  --output-format <fmt>   text, json, or stream-json (NDJSON events)

SWARM OPTIONS:
  --cwd <PATH>            Workspace (default: current directory)
  --plan-model <ROUTE> --critic-model <ROUTE> --worker-model <ROUTE>
  --parallel <1-4> --no-worktrees
  --json

Global options (common): --help, --version, --root <path> (for MCP server mode)."#;

const DOCS_IMPORTER: &str = r#"# Importer
TUI: `/import`. Desktop: Settings/Import flow.
Use importer to bring existing project context/config into fcode.

Typical inputs:
- project path (workspace root)
- existing MCP/server definitions
- provider/model preferences

Outputs:
- updates the data folder's mcp.json or project config as selected
- preserves explicit user choices; no hidden route changes

CLI support:
- `fcode mcp add ...` / `fcode providers add ...` for explicit imports."#;

const DOCS_ARTIFACTS: &str = r#"# Artifacts
fcode stores local operational artifacts under the config/data dirs (issue #114: one resolver for all surfaces):
- <config dir>/providers.toml      provider/model config (config dir: Windows %APPDATA%\fcode, else $XDG_CONFIG_HOME/fcode, else ~/.config/fcode)
- <config dir>/settings.toml       UI/telemetry/settings
- <data dir>/mcp.json              MCP server registry (Windows %LOCALAPPDATA%\fcode, else $XDG_DATA_HOME/fcode or ~/.local/share/fcode)
- <data dir>/schedules.json        automations
- <data dir>/fcode.sqlite3         session journal
- <config dir>/plugins/            user plugins
- .fcode/plugins/                  workspace plugins (project-local)
- .agents/skills/                  workspace skills

Session/runtime artifacts are managed by fcode daemon/runtime; do not commit secrets."#;

const DOCS_TOPICS: &[(&str, &str)] = &[
    ("providers", DOCS_PROVIDERS),
    ("mcp", DOCS_MCP),
    ("automations", DOCS_AUTOMATIONS),
    ("plugins", DOCS_PLUGINS),
    ("swarm", DOCS_SWARM),
    ("telemetry", DOCS_TELEMETRY),
    ("permissions", DOCS_PERMISSIONS),
    ("themes", DOCS_THEMES),
    ("shortcuts", DOCS_SHORTCUTS),
    ("cli", DOCS_CLI),
    ("importer", DOCS_IMPORTER),
    ("artifacts", DOCS_ARTIFACTS),
];

fn docs_handler(_context: &ToolContext, arguments: Value) -> Result<Value, McpServerError> {
    let input: DocsInput = parse(DOCS_TOOL, arguments)?;
    let topic = input
        .topic
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("all")
        .to_ascii_lowercase();
    let query = input
        .query
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase);

    let selected: Vec<(&str, &str)> = if topic == "all" {
        DOCS_TOPICS.to_vec()
    } else {
        let Some(found) = DOCS_TOPICS.iter().copied().find(|(name, _)| *name == topic) else {
            let allowed = DOCS_TOPICS
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(McpServerError::Handler(format!(
                "unknown docs topic `{topic}`; use one of: {allowed}, all"
            )));
        };
        vec![found]
    };

    let mut sections = Vec::new();
    for (name, content) in selected {
        let matches_query = query.as_ref().is_none_or(|needle| {
            name.contains(needle) || content.to_ascii_lowercase().contains(needle)
        });
        if !matches_query {
            continue;
        }
        let rendered = if let Some(needle) = &query {
            let lines = content
                .lines()
                .filter(|line| {
                    let lower = line.to_ascii_lowercase();
                    lower.contains(needle) || line.starts_with('#') || line.trim().is_empty()
                })
                .collect::<Vec<_>>();
            if lines.is_empty() {
                content.to_string()
            } else {
                lines.join("\n")
            }
        } else {
            content.to_string()
        };
        sections.push(serde_json::json!({"topic": name, "content": rendered}));
    }

    Ok(serde_json::json!({
        "tool": DOCS_TOOL,
        "topic": topic,
        "query": input.query,
        "topics": DOCS_TOPICS.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        "count": sections.len(),
        "sections": sections,
    }))
}

/// Whether a preset exposes a tool.
#[must_use]
pub fn preset_allows(preset: crate::presets::Preset, name: &str) -> bool {
    use crate::presets::Preset;
    match preset {
        Preset::Filesystem => matches!(
            name,
            READ_TOOL | EDIT_TOOL | SEARCH_TOOL | POLICY_TOOL | TOOL_SEARCH
        ),
        Preset::Git => matches!(
            name,
            GIT_STATUS_TOOL
                | GIT_DIFF_TOOL
                | WORKTREE_LIST_TOOL
                | WORKTREE_CREATE_TOOL
                | WORKTREE_REMOVE_TOOL
                | POLICY_TOOL
                | TOOL_SEARCH
        ),
        Preset::Memory => matches!(
            name,
            MEMORY_PUT_TOOL | MEMORY_SEARCH_TOOL | POLICY_TOOL | TOOL_SEARCH
        ),
        Preset::Web => matches!(name, WEB_FETCH_TOOL | POLICY_TOOL | TOOL_SEARCH),
        Preset::Diagnostics => matches!(name, DIAGNOSTICS_TOOL | POLICY_TOOL | TOOL_SEARCH),
        Preset::Docs => matches!(name, DOCS_TOOL | POLICY_TOOL | TOOL_SEARCH),
    }
}

/// Extend the canonical tool registry with the domain presets.
#[must_use]
pub fn domain_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: GIT_STATUS_TOOL,
            description: "Read git status for this workspace.",
            schema: schema_of::<GitStatusInput>(),
            read_only: true,
            kind: ToolKind::Core,
            handler: git_status_handler,
        },
        ToolSpec {
            name: GIT_DIFF_TOOL,
            description: "Read a bounded, colored-free git diff.",
            schema: schema_of::<GitDiffInput>(),
            read_only: true,
            kind: ToolKind::Core,
            handler: git_diff_handler,
        },
        ToolSpec {
            name: MEMORY_PUT_TOOL,
            description: "Append one CoALA memory item to .fcode/memory.jsonl.",
            schema: schema_of::<MemoryPutInput>(),
            read_only: false,
            kind: ToolKind::Core,
            handler: memory_put_handler,
        },
        ToolSpec {
            name: MEMORY_SEARCH_TOOL,
            description: "Search workspace-local CoALA memory.",
            schema: schema_of::<MemorySearchInput>(),
            read_only: true,
            kind: ToolKind::Core,
            handler: memory_search_handler,
        },
        ToolSpec {
            name: WEB_FETCH_TOOL,
            description: "Fetch a public HTTPS URL through the SSRF guard.",
            schema: schema_of::<WebFetchInput>(),
            read_only: true,
            kind: ToolKind::Core,
            handler: web_fetch_handler,
        },
        ToolSpec {
            name: DIAGNOSTICS_TOOL,
            description: "Report workspace and toolchain diagnostics without running a build.",
            schema: schema_of::<DiagnosticsInput>(),
            read_only: true,
            kind: ToolKind::Core,
            handler: diagnostics_handler,
        },
        ToolSpec {
            name: DOCS_TOOL,
            description: "Return embedded fcode docs, config schemas, CLI reference, and recipes.",
            schema: schema_of::<DocsInput>(),
            read_only: true,
            kind: ToolKind::Core,
            handler: docs_handler,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(dir: &std::path::Path) -> ToolContext {
        ToolContext::new(dir, true).expect("context")
    }

    fn valid_stale_hash(hash: &str) -> String {
        let mut chars: Vec<char> = hash.chars().collect();
        chars[0] = if chars[0] == '0' { '1' } else { '0' };
        chars.into_iter().collect()
    }

    #[test]
    fn concurrent_edits_to_one_anchor_apply_exactly_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("race.txt");
        std::fs::write(&path, "alpha\nbeta\ngamma\n").expect("write");
        let context = context(dir.path());
        let read = read_handler(&context, serde_json::json!({"path": "race.txt"})).expect("read");
        let read: ReadOutput = serde_json::from_value(read).expect("decode");
        let anchor = read.lines[1].clone();
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let mut handles = Vec::new();
        for index in 0..8 {
            let context = context.clone();
            let barrier = Arc::clone(&barrier);
            let anchor = anchor.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                edit_handler(
                    &context,
                    serde_json::json!({
                        "path": "race.txt",
                        "edits": [{
                            "line": anchor.line,
                            "hash": anchor.hash,
                            "text": format!("winner-{index}")
                        }]
                    }),
                )
                .is_ok()
            }));
        }
        let successes = handles
            .into_iter()
            .map(|handle| handle.join().expect("join"))
            .filter(|success| *success)
            .count();
        assert_eq!(successes, 1, "exactly one anchored edit may win");
        let content = std::fs::read_to_string(&path).expect("read");
        assert!(content.starts_with("alpha\nwinner-"));
        assert!(content.ends_with("\ngamma\n"));
        assert_eq!(content.lines().count(), 3);
    }

    #[test]
    fn read_returns_anchors_and_ranges() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("main.rs"),
            "fn main() {\n    println!();\n}\n",
        )
        .expect("write");
        let context = context(dir.path());
        let value = read_handler(
            &context,
            serde_json::json!({"path": "main.rs", "start_line": 2, "end_line": 3}),
        )
        .expect("read");
        let output: ReadOutput = serde_json::from_value(value).expect("decode");
        assert_eq!(output.total_lines, 3);
        assert_eq!(output.lines.len(), 2);
        assert_eq!(output.lines[0].line, 2);
        assert_eq!(output.lines[0].hash.len(), fcode_tools::HASH_CHARS);
        assert!(output.lines[0].text.contains("println"));
    }

    #[test]
    fn edit_applies_an_anchor_and_rejects_stale_hashes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "one\ntwo\n").expect("write");
        let context = context(dir.path());
        let read = read_handler(&context, serde_json::json!({"path": "file.txt"})).expect("read");
        let read: ReadOutput = serde_json::from_value(read).expect("decode");
        let second = &read.lines[1];
        let value = edit_handler(
            &context,
            serde_json::json!({
                "path": "file.txt",
                "edits": [{"line": second.line, "hash": second.hash, "text": "TWO"}]
            }),
        )
        .expect("edit");
        let output: EditOutput = serde_json::from_value(value).expect("decode");
        assert_eq!(output.applied, 1);
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "one\nTWO\n");

        assert!(
            edit_handler(
                &context,
                serde_json::json!({
                    "path": "file.txt",
                    "edits": [{"line": 1, "hash": valid_stale_hash(&read.lines[0].hash), "text": "x"}]
                }),
            )
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "one\nTWO\n");
    }

    #[test]
    fn docs_cli_and_shortcuts_match_current_cli_help_surface() {
        let dir = tempfile::tempdir().expect("tempdir");
        let context = context(dir.path());
        let cli = docs_handler(&context, serde_json::json!({"topic": "cli"})).expect("cli docs");
        let content = cli["sections"][0]["content"].as_str().expect("content");
        for needle in [
            "fcode run <prompt>",
            "fcode swarm <goal>",
            "fcode daemon [OPTIONS]",
            "fcode acp [--protocol 1|2]",
            "fcode notes <COMMAND> ...",
            "fcode bug-report [--json]",
            "fcode update [--check|--yes]",
            "--runtime-mode <mode>",
            "--output-format <fmt>",
            "--plan-model <ROUTE>",
            "--no-worktrees",
        ] {
            assert!(content.contains(needle), "missing `{needle}` in cli docs");
        }
        let shortcuts = docs_handler(&context, serde_json::json!({"topic": "shortcuts"}))
            .expect("shortcut docs");
        let shortcuts = shortcuts["sections"][0]["content"]
            .as_str()
            .expect("content");
        assert!(shortcuts.contains("fcode notes <COMMAND> ..."));
    }

    #[test]
    fn search_finds_content_and_policy_reports_escapes() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("notes.md"), "unique-token-here\n").expect("write");
        let context = context(dir.path());
        let hits =
            search_handler(&context, serde_json::json!({"query": "unique-token"})).expect("search");
        let hits: SearchOutput = serde_json::from_value(hits).expect("decode");
        assert_eq!(hits.count, 1);
        assert_eq!(hits.hits[0].line, Some(1));

        let denied = policy_handler(
            &context,
            serde_json::json!({"path": "../outside.txt", "access": "read"}),
        )
        .expect("policy");
        let denied: PolicyOutput = serde_json::from_value(denied).expect("decode");
        assert!(!denied.allowed);
    }

    #[test]
    fn web_fetch_url_validation_and_redirect_key_strip_fragments() {
        assert!(validate_fetch_url("http://example.com").is_err());
        assert!(validate_fetch_url("https://user:pass@example.com").is_err());
        assert!(validate_fetch_url("https://localhost/secret").is_err());
        assert!(validate_fetch_url("https://metadata.google.internal/x").is_err());
        assert!(validate_fetch_url("https://printer.local/status").is_err());
        let ok_a = validate_fetch_url("https://ftooling.dev/fcode#section-1").expect("valid");
        let ok_b = validate_fetch_url("https://ftooling.dev/fcode#section-2").expect("valid");
        assert_eq!(fetch_redirect_key(&ok_a.0), fetch_redirect_key(&ok_b.0));
    }

    #[test]
    fn memory_search_modes_and_short_query_hybrid() {
        let dir = tempfile::tempdir().expect("tempdir");
        let context = context(dir.path());
        let memory_dir = dir.path().join(".fcode");
        std::fs::create_dir_all(&memory_dir).expect("memory dir");
        std::fs::write(
            memory_dir.join("memory.jsonl"),
            concat!(
                "{\"layer\":\"semantic\",\"content\":\"fix db index for session lookup\",\"at\":1}\n",
                "{\"layer\":\"semantic\",\"content\":\"banana pancake recipe\",\"at\":2}\n"
            ),
        )
        .expect("memory");

        let exact = memory_search_handler(
            &context,
            serde_json::json!({"query": "db", "mode": "exact", "limit": 10}),
        )
        .expect("exact");
        assert_eq!(exact["mode"], "exact");
        assert_eq!(exact["count"], 1);
        assert_eq!(
            exact["hits"][0]["content"],
            "fix db index for session lookup"
        );

        let hybrid = memory_search_handler(
            &context,
            serde_json::json!({"query": "db", "mode": "hybrid", "limit": 10}),
        )
        .expect("hybrid");
        assert_eq!(hybrid["mode"], "hybrid");
        assert_eq!(hybrid["count"], 1);
        assert_eq!(
            hybrid["hits"][0]["content"],
            "fix db index for session lookup"
        );
        assert!(
            hybrid["hits"][0]["rerank_score"].is_number(),
            "hybrid mode should attach rerank_score"
        );

        let local = memory_search_handler(
            &context,
            serde_json::json!({"query": "db", "mode": "local", "limit": 10}),
        )
        .expect("local");
        assert_eq!(local["mode"], "hybrid");
        assert_eq!(local["count"], 1);

        let invalid =
            memory_search_handler(&context, serde_json::json!({"query": "db", "mode": "nope"}))
                .expect_err("invalid mode must fail");
        assert!(invalid.to_string().contains("unknown mode"));

        let paraphrase = memory_search_handler(
            &context,
            serde_json::json!({"query": "session index fix", "mode": "hybrid", "limit": 10}),
        )
        .expect("paraphrase hybrid");
        assert_eq!(paraphrase["mode"], "hybrid");
        assert!(
            paraphrase["hits"]
                .as_array()
                .expect("hits")
                .iter()
                .any(|hit| hit["content"] == "fix db index for session lookup"),
            "hybrid fallback should recover paraphrase match"
        );
    }

    #[test]
    fn memory_search_hybrid_keeps_paraphrase_when_lexical_hit_exists() {
        let dir = tempfile::tempdir().expect("tempdir");
        let context = context(dir.path());
        let memory_dir = dir.path().join(".fcode");
        std::fs::create_dir_all(&memory_dir).expect("memory dir");
        std::fs::write(
            memory_dir.join("memory.jsonl"),
            format!(
                "{}\n{}\n",
                serde_json::json!({"layer":"semantic","content":"memory leak in the allocator during indexing","at":1}),
                serde_json::json!({"layer":"semantic","content": format!("allocator heap leak {}", "banana pancake recipe ".repeat(200)), "at":2})
            ),
        )
        .expect("memory");

        let hybrid = memory_search_handler(
            &context,
            serde_json::json!({"query": "allocator heap leak", "mode": "hybrid", "limit": 10}),
        )
        .expect("hybrid");
        let hits = hybrid["hits"].as_array().expect("hits");
        assert!(
            hits.iter()
                .any(|hit| hit["content"] == "memory leak in the allocator during indexing"),
            "paraphrase-relevant record must remain when a lexical hit exists"
        );
    }
}
