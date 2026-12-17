// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Workspace-bound tool dispatcher for the engine-owned agent loop.
//!
//! The engine passes the canonical session workspace with every invocation, so
//! one dispatcher safely serves sessions in different repositories. Every path
//! is resolved and authorized before use. Shell execution is policy-gated, runs
//! with the workspace as its current directory, has a hard timeout, and is
//! disabled by `FCODE_DENY_SHELL=1`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use fcode_core::{CoreError, ToolDispatcher, ToolInvocation};
use fcode_plugin::{CordisRuntime, MiddlewareDecision};
use fcode_tools::hash_edit::{EditOp, HashAnchor};
use fcode_tools::{Access, Policy, SearchEngine, apply_edits, read_anchored};
use serde::Deserialize;
use serde_json::Value;
use tokio::io::AsyncReadExt;

use crate::checkpoints::CheckpointStore;
use crate::permission::PermissionRegistry;
use crate::read_only::ReadOnlyRegistry;

/// Maximum bytes returned from one tool invocation.
pub const MAX_TOOL_OUTPUT: usize = 32 * 1024;
/// Maximum shell runtime.
pub const SHELL_TIMEOUT: Duration = Duration::from_secs(180);

/// Real filesystem, search, and shell dispatcher.
#[derive(Debug, Clone)]
pub struct WorkspaceDispatcher {
    allow_shell: bool,
    read_only: ReadOnlyRegistry,
    checkpoints: Option<Arc<CheckpointStore>>,
    permission: Option<Arc<PermissionRegistry>>,
    plugins: Option<Arc<RwLock<CordisRuntime>>>,
}

impl Default for WorkspaceDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceDispatcher {
    /// Build a dispatcher; shell is enabled unless `FCODE_DENY_SHELL=1`.
    #[must_use]
    pub fn new() -> Self {
        // Fail closed: any value other than an explicit allow disables shell.
        let allow_shell = !std::env::var("FCODE_DENY_SHELL")
            .ok()
            .map(|value| {
                let value = value.trim().to_ascii_lowercase();
                !matches!(value.as_str(), "0" | "false" | "no" | "off" | "allow")
            })
            .unwrap_or(false);
        Self {
            allow_shell,
            read_only: ReadOnlyRegistry::new(),
            checkpoints: None,
            permission: None,
            plugins: None,
        }
    }

    /// Attach the Cordis plugin runtime for pre-tool middleware evaluation.
    #[must_use]
    pub fn with_plugins(mut self, plugins: Arc<RwLock<CordisRuntime>>) -> Self {
        self.plugins = Some(plugins);
        self
    }

    /// Attach the durable checkpoint store used by `/undo`.
    #[must_use]
    pub fn with_checkpoints(mut self, store: Arc<CheckpointStore>) -> Self {
        self.checkpoints = Some(store);
        self
    }

    /// Attach the session-scoped permission registry.
    #[must_use]
    pub fn with_permissions(mut self, registry: Arc<PermissionRegistry>) -> Self {
        self.permission = Some(registry);
        self
    }

    /// Attach the session-scoped read-only registry.
    #[must_use]
    pub fn with_read_only(mut self, registry: ReadOnlyRegistry) -> Self {
        self.read_only = registry;
        self
    }

    /// Disable shell execution.
    #[must_use]
    pub fn without_shell(mut self) -> Self {
        self.allow_shell = false;
        self
    }

    fn policy(&self, workspace: &Path) -> Result<Policy, CoreError> {
        Policy::new(workspace)
            .map(|policy| policy.with_shell(self.allow_shell))
            .map_err(tools_error)
    }

    fn authorize(policy: &Policy, path: &str, access: Access) -> Result<PathBuf, CoreError> {
        let candidate = Path::new(path);
        let candidate = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            policy.root().join(candidate)
        };
        policy
            .authorize_path(candidate, access)
            .map_err(tools_error)
    }

    fn read_file(policy: &Policy, arguments: &Value) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            path: String,
            #[serde(default)]
            start_line: Option<u32>,
            #[serde(default)]
            end_line: Option<u32>,
        }
        let args: Args = parse(arguments)?;
        let path = Self::authorize(policy, &args.path, Access::Read)?;
        let file = read_anchored(&path).map_err(tools_error)?;
        if args.start_line.is_none() && args.end_line.is_none() {
            return Ok(bounded(file.render()));
        }
        let total = u32::try_from(file.len()).unwrap_or(u32::MAX);
        let start = args.start_line.unwrap_or(1).max(1).min(total.max(1));
        let end = args.end_line.unwrap_or(total).max(start).min(total.max(1));
        let mut out = Vec::new();
        for line in start..=end {
            if let (Some(text), Some(anchor)) = (file.line(line), file.anchor(line)) {
                out.push(format!("{anchor}|{text}"));
            }
        }
        Ok(bounded(out.join("\n")))
    }

    fn search(policy: &Policy, arguments: &Value) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            query: String,
            #[serde(default)]
            limit: Option<usize>,
        }
        let args: Args = parse(arguments)?;
        let mut engine = SearchEngine::new(policy.root()).with_policy(Arc::new(policy.clone()));
        if let Some(limit) = args.limit {
            engine = engine.with_limit(limit);
        }
        let hits = engine.search(&args.query).map_err(tools_error)?;
        let mut out = Vec::new();
        for hit in hits {
            match (hit.line, hit.text) {
                (Some(line), Some(text)) => {
                    out.push(format!("{}:{line}: {text}", hit.path.display()))
                }
                _ => out.push(hit.path.display().to_string()),
            }
        }
        Ok(bounded(out.join("\n")))
    }

    fn edit_file(
        &self,
        policy: &Policy,
        arguments: &Value,
        invocation: &ToolInvocation,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct EditArg {
            op: String,
            line: u32,
            hash: String,
            #[serde(default)]
            text: Option<String>,
        }
        #[derive(Deserialize)]
        struct Args {
            path: String,
            edits: Vec<EditArg>,
        }
        let args: Args = parse(arguments)?;
        let path = Self::authorize(policy, &args.path, Access::Write)?;
        let before = read_anchored(&path).map_err(tools_error)?;
        if let Some(store) = &self.checkpoints {
            let old = std::fs::read(&path)
                .map_err(|error| CoreError::Workspace(format!("checkpoint read: {error}")))?;
            store
                .save(
                    invocation.session_id,
                    invocation.turn_id,
                    invocation.call_id,
                    policy.root(),
                    &path,
                    true,
                    &old,
                )
                .map_err(CoreError::Workspace)?;
        }
        let mut ops = Vec::new();
        let mut diff = Vec::new();
        let mut edits = args.edits;
        // Anchors refer to the original file. Sorting by ascending line lets the
        // visible diff carry truthful old/new line numbers for split review.
        edits.sort_by_key(|edit| edit.line);
        let mut delta = 0i64;
        for edit in edits {
            let anchor = HashAnchor::new(edit.line, edit.hash).map_err(tools_error)?;
            let original = before.line(edit.line).unwrap_or_default().to_string();
            let old_line = i64::from(edit.line) + delta;
            match edit.op.as_str() {
                "replace" => {
                    let text = edit.text.unwrap_or_default();
                    diff.push(format!("- {old_line} | {original}"));
                    for (offset, line) in text.lines().enumerate() {
                        diff.push(format!("+ {} | {line}", old_line + offset as i64));
                    }
                    delta += text.lines().count() as i64 - 1;
                    ops.push(EditOp::Replace { anchor, text });
                }
                "delete" => {
                    diff.push(format!("- {old_line} | {original}"));
                    delta -= 1;
                    ops.push(EditOp::Delete { anchor });
                }
                "insert_after" => {
                    let text = edit.text.unwrap_or_default();
                    for (offset, line) in text.lines().enumerate() {
                        diff.push(format!("+ {} | {line}", old_line + 1 + offset as i64));
                    }
                    delta += text.lines().count() as i64;
                    ops.push(EditOp::InsertAfter { anchor, text });
                }
                other => {
                    return Err(CoreError::InvalidRequest(format!(
                        "unknown edit op `{other}`; use replace, delete, or insert_after"
                    )));
                }
            }
        }
        if ops.is_empty() {
            return Err(CoreError::InvalidRequest(
                "edit_file requires at least one edit".to_string(),
            ));
        }
        let receipt = apply_edits(&path, &ops).map_err(tools_error)?;
        let mut out = format!(
            "applied {} edit(s) to {} ({} -> {} lines)\n{}",
            receipt.applied,
            receipt.path.display(),
            receipt.lines_before,
            receipt.lines_after,
            diff.join("\n")
        );
        truncate_utf8(&mut out, MAX_TOOL_OUTPUT);
        Ok(out)
    }

    fn write_file(
        &self,
        policy: &Policy,
        arguments: &Value,
        invocation: &ToolInvocation,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            path: String,
            content: String,
        }
        let args: Args = parse(arguments)?;
        let path = Self::authorize(policy, &args.path, Access::Write)?;
        let previous = std::fs::read(&path).unwrap_or_default();
        if let Some(store) = &self.checkpoints {
            let existed = path.exists();
            let old = if existed {
                std::fs::read(&path)
                    .map_err(|error| CoreError::Workspace(format!("checkpoint read: {error}")))?
            } else {
                Vec::new()
            };
            store
                .save(
                    invocation.session_id,
                    invocation.turn_id,
                    invocation.call_id,
                    policy.root(),
                    &path,
                    existed,
                    &old,
                )
                .map_err(CoreError::Workspace)?;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| CoreError::Workspace(format!("create parent: {error}")))?;
        }
        let parent = path
            .parent()
            .ok_or_else(|| CoreError::Workspace("file has no parent directory".to_string()))?;
        let temp = parent.join(format!(".fcode-write-{}.tmp", uuid::Uuid::now_v7()));
        {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&temp)
                .map_err(|error| CoreError::Workspace(format!("write temp: {error}")))?;
            std::io::Write::write_all(&mut file, args.content.as_bytes())
                .map_err(|error| CoreError::Workspace(format!("write temp: {error}")))?;
        }
        if let Err(error) = std::fs::rename(&temp, &path) {
            let _ = std::fs::remove_file(&temp);
            return Err(CoreError::Workspace(format!(
                "atomic write {}: {error}",
                path.display()
            )));
        }
        let mut diff = Vec::new();
        for (index, line) in String::from_utf8_lossy(&previous).lines().enumerate() {
            diff.push(format!("- {} | {line}", index + 1));
        }
        for (index, line) in args.content.lines().enumerate() {
            diff.push(format!("+ {} | {line}", index + 1));
        }
        let mut out = format!(
            "wrote {} bytes to {}\n{}",
            args.content.len(),
            path.display(),
            diff.join("\n")
        );
        truncate_utf8(&mut out, MAX_TOOL_OUTPUT);
        Ok(out)
    }

    fn list_dir(policy: &Policy, arguments: &Value) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(default)]
            path: Option<String>,
        }
        let args: Args = parse(arguments)?;
        let root = match args.path {
            Some(path) => Self::authorize(policy, &path, Access::Read)?,
            None => policy.root().to_path_buf(),
        };
        let mut entries = std::fs::read_dir(&root)
            .map_err(|error| CoreError::Workspace(format!("list_dir: {error}")))?
            .flatten()
            .map(|entry| {
                let kind = if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    "dir "
                } else {
                    "file"
                };
                let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
                format!("{kind} {size:>10} {}", entry.file_name().to_string_lossy())
            })
            .collect::<Vec<_>>();
        entries.sort();
        Ok(bounded(entries.join("\n")))
    }

    fn glob_files(policy: &Policy, arguments: &Value) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            pattern: String,
            #[serde(default)]
            limit: Option<usize>,
        }
        let args: Args = parse(arguments)?;
        if args.pattern.trim().is_empty() || args.pattern.contains("..") {
            return Err(CoreError::InvalidRequest(
                "glob pattern must be non-empty and must not contain `..`".to_string(),
            ));
        }
        let pattern = policy.root().join(&args.pattern).display().to_string();
        let limit = args.limit.unwrap_or(200).min(1000);
        let mut files = Vec::new();
        for entry in glob::glob(&pattern)
            .map_err(|error| CoreError::InvalidRequest(error.to_string()))?
            .flatten()
        {
            if files.len() >= limit {
                break;
            }
            if entry.is_file()
                && let Ok(relative) = entry.strip_prefix(policy.root())
            {
                files.push(relative.display().to_string());
            }
        }
        files.sort();
        Ok(bounded(files.join("\n")))
    }

    fn delete_file(
        &self,
        policy: &Policy,
        arguments: &Value,
        invocation: &ToolInvocation,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            path: String,
        }
        let args: Args = parse(arguments)?;
        let path = Self::authorize(policy, &args.path, Access::Write)?;
        if !path.is_file() {
            return Err(CoreError::InvalidRequest(format!(
                "{} is not a file",
                path.display()
            )));
        }
        if let Some(store) = &self.checkpoints {
            let old = std::fs::read(&path)
                .map_err(|error| CoreError::Workspace(format!("checkpoint read: {error}")))?;
            store
                .save(
                    invocation.session_id,
                    invocation.turn_id,
                    invocation.call_id,
                    policy.root(),
                    &path,
                    true,
                    &old,
                )
                .map_err(CoreError::Workspace)?;
        }
        std::fs::remove_file(&path).map_err(|error| CoreError::Workspace(error.to_string()))?;
        Ok(format!("deleted {}", path.display()))
    }

    async fn git_read(
        &self,
        policy: &Policy,
        arguments: &Value,
        subcommand: &str,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(default)]
            limit: Option<usize>,
        }
        let args: Args = parse(arguments).unwrap_or(Args { limit: None });
        let limit = args.limit.unwrap_or(30).min(200);
        let command_args = match subcommand {
            "status" => vec!["status".to_string(), "--short".to_string()],
            "diff" => vec!["diff".to_string(), "--stat".to_string()],
            "log" => vec![
                "log".to_string(),
                format!("-n{limit}"),
                "--oneline".to_string(),
                "--decorate".to_string(),
            ],
            _ => {
                return Err(CoreError::InvalidRequest(format!(
                    "unknown git read `{subcommand}`"
                )));
            }
        };
        // Read-only git commands are fixed argv and never interpolate user
        // strings. They run without the shell sandbox because git opens
        // /dev/null read-write; arbitrary shell execution still goes through
        // `run_command` and the full Landlock helper.
        let mut command = tokio::process::Command::new("git");
        command
            .arg("-C")
            .arg(policy.root())
            .arg("-c")
            .arg("core.fsmonitor=false")
            .arg("--no-pager")
            .args(&command_args)
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        command.env("GIT_PAGER", "cat").env("PAGER", "cat");
        sanitize_environment(&mut command, policy.root());
        let mut child = command
            .spawn()
            .map_err(|error| CoreError::Backend(format!("spawn git: {error}")))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let output = tokio::time::timeout(SHELL_TIMEOUT, async {
            let ((stdout, stdout_truncated), (stderr, stderr_truncated), status) =
                tokio::join!(read_bounded(stdout), read_bounded(stderr), child.wait());
            (stdout, stdout_truncated, stderr, stderr_truncated, status)
        })
        .await
        .map_err(|_| CoreError::Backend("git timed out".to_string()))?;
        let (stdout, stdout_truncated, stderr, stderr_truncated, status) = output;
        let exit_code = status
            .as_ref()
            .map(|status| status.code().unwrap_or(-1))
            .unwrap_or(-1);
        let mut text = format!(
            "exit={exit_code}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            String::from_utf8_lossy(&stdout).trim_end(),
            String::from_utf8_lossy(&stderr).trim_end()
        );
        if stdout_truncated || stderr_truncated {
            text.push_str("\n… output truncated");
        }
        truncate_utf8(&mut text, MAX_TOOL_OUTPUT);
        if status.is_ok_and(|status| status.success()) {
            Ok(text)
        } else {
            Err(CoreError::Backend(text))
        }
    }

    async fn web_fetch(arguments: &Value) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            url: String,
        }
        let args: Args = parse(arguments)?;
        let text = crate::net_tools::web_fetch(&args.url)
            .await
            .map_err(CoreError::Backend)?;
        Ok(bounded(text))
    }

    async fn docs_lookup(arguments: &Value) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            ecosystem: String,
            name: String,
            #[serde(default)]
            version: Option<String>,
        }
        let args: Args = parse(arguments)?;
        let text =
            crate::net_tools::docs_lookup(&args.ecosystem, &args.name, args.version.as_deref())
                .await
                .map_err(CoreError::Backend)?;
        Ok(bounded(text))
    }

    async fn project_diagnostics(
        &self,
        policy: &Policy,
        arguments: &Value,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(default = "auto_kind")]
            kind: String,
        }
        fn auto_kind() -> String {
            "auto".to_string()
        }
        let args: Args = parse(arguments)?;
        let root = policy.root();
        let kind = if args.kind == "auto" {
            if root.join("Cargo.toml").exists() {
                "cargo".to_string()
            } else if root.join("package.json").exists() {
                "npm".to_string()
            } else if root.join("pyproject.toml").exists() || root.join("pytest.ini").exists() {
                "pytest".to_string()
            } else if root.join("go.mod").exists() {
                "go".to_string()
            } else {
                return Err(CoreError::InvalidRequest(
                    "cannot detect a project: no Cargo.toml, package.json, pyproject.toml, \
                     pytest.ini, or go.mod in the workspace root"
                        .to_string(),
                ));
            }
        } else {
            args.kind
        };
        let (program, command_args) = match kind.as_str() {
            "cargo" => (
                "cargo",
                vec![
                    "check",
                    "--workspace",
                    "--all-targets",
                    "--message-format=short",
                ],
            ),
            "npm" => ("npm", vec!["test"]),
            "pytest" => ("pytest", vec!["-q"]),
            "go" => ("go", vec!["vet", "./..."]),
            other => {
                return Err(CoreError::InvalidRequest(format!(
                    "unknown diagnostics kind `{other}`; use auto, cargo, npm, pytest, or go"
                )));
            }
        };
        let started = std::time::Instant::now();
        let result = self
            .run_command(
                policy,
                &serde_json::json!({
                    "program": program,
                    "args": &command_args,
                }),
            )
            .await;
        let elapsed_ms = started.elapsed().as_millis();
        match result {
            Ok(output) => Ok(bounded(format!(
                "kind: {kind}\ncommand: {program} {}\nstatus: passed\nduration_ms: {elapsed_ms}\n\n{output}",
                command_args.join(" ")
            ))),
            Err(error) => Ok(bounded(format!(
                "kind: {kind}\ncommand: {program} {}\nstatus: failed\nduration_ms: {elapsed_ms}\n\n{error}",
                command_args.join(" ")
            ))),
        }
    }

    async fn run_command(&self, policy: &Policy, arguments: &Value) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            program: String,
            #[serde(default)]
            args: Vec<String>,
            #[serde(default)]
            cwd: Option<String>,
        }
        let args: Args = parse(arguments)?;
        if !self.allow_shell {
            return Err(CoreError::InvalidRequest(
                "shell execution is disabled by policy".to_string(),
            ));
        }
        let borrowed = args.args.iter().map(String::as_str).collect::<Vec<_>>();
        policy
            .authorize_command(&args.program, &borrowed)
            .map_err(tools_error)?;
        let cwd = match args.cwd {
            Some(cwd) => Self::authorize(policy, &cwd, Access::Read)?,
            None => policy.root().to_path_buf(),
        };
        let mut command = sandboxed_command(&args.program, &args.args, policy.root())?;
        command
            .current_dir(&cwd)
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        sanitize_environment(&mut command, policy.root());
        let mut child = command
            .spawn()
            .map_err(|error| CoreError::Backend(format!("spawn {}: {error}", args.program)))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let output = tokio::time::timeout(SHELL_TIMEOUT, async {
            let ((stdout, stdout_truncated), (stderr, stderr_truncated), status) =
                tokio::join!(read_bounded(stdout), read_bounded(stderr), child.wait());
            (stdout, stdout_truncated, stderr, stderr_truncated, status)
        })
        .await
        .map_err(|_| {
            CoreError::Backend(format!(
                "command timed out after {}s: {}",
                SHELL_TIMEOUT.as_secs(),
                args.program
            ))
        })?;
        let (stdout, stdout_truncated, stderr, stderr_truncated, status) = output;
        let exit_code = status
            .as_ref()
            .map(|status| status.code().unwrap_or(-1))
            .unwrap_or(-1);
        let success = status.is_ok_and(|status| status.success());
        let mut text = format!(
            "exit={exit_code}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            String::from_utf8_lossy(&stdout).trim_end(),
            String::from_utf8_lossy(&stderr).trim_end()
        );
        if stdout_truncated || stderr_truncated {
            text.push_str("\n… output truncated");
        }
        truncate_utf8(&mut text, MAX_TOOL_OUTPUT);
        if success {
            Ok(text)
        } else {
            Err(CoreError::Backend(text))
        }
    }
}

#[async_trait]
impl ToolDispatcher for WorkspaceDispatcher {
    async fn dispatch(&self, invocation: ToolInvocation) -> Result<String, CoreError> {
        if self.read_only.is_read_only(invocation.session_id)
            && !matches!(
                invocation.tool.as_str(),
                "read_file"
                    | "search"
                    | "web_fetch"
                    | "docs_lookup"
                    | "list_dir"
                    | "glob_files"
                    | "git_status"
                    | "git_diff"
                    | "git_log"
            )
        {
            return Err(CoreError::InvalidRequest(format!(
                "tool `{}` is denied: this swarm role is read-only",
                invocation.tool
            )));
        }
        if let Some(registry) = &self.permission {
            let mode = registry.mode(invocation.session_id);
            let read_tool = matches!(
                invocation.tool.as_str(),
                "read_file"
                    | "search"
                    | "web_fetch"
                    | "docs_lookup"
                    | "list_dir"
                    | "glob_files"
                    | "git_status"
                    | "git_diff"
                    | "git_log"
            );
            if mode.is_read_only() && !read_tool {
                return Err(CoreError::InvalidRequest(format!(
                    "tool `{}` is denied in {} mode; switch to auto-edit to allow mutations",
                    invocation.tool,
                    mode.as_str()
                )));
            }
            if !mode.allows_shell()
                && matches!(
                    invocation.tool.as_str(),
                    "run_command" | "project_diagnostics"
                )
            {
                return Err(CoreError::InvalidRequest(format!(
                    "tool `{}` is denied in {} mode; switch to swarm-auto to allow shell execution",
                    invocation.tool,
                    mode.as_str()
                )));
            }
        }
        let mut plugin_note: Option<String> = None;
        if let Some(plugins) = &self.plugins {
            let decision = {
                let guard = plugins.read().unwrap_or_else(|e| e.into_inner());
                guard.evaluate_pre_tool(&invocation.tool, &invocation.arguments.to_string())
            };
            match decision {
                MiddlewareDecision::Allow => {}
                MiddlewareDecision::Deny { plugin, reason } => {
                    return Err(CoreError::InvalidRequest(format!(
                        "tool `{}` blocked by plugin `{plugin}`: {reason}",
                        invocation.tool
                    )));
                }
                MiddlewareDecision::Annotate { plugin, note } => {
                    plugin_note = Some(format!("[plugin:{plugin}] {note}"));
                }
            }
        }
        let policy = self.policy(&invocation.cwd)?;
        let result = match invocation.tool.as_str() {
            "read_file" => Self::read_file(&policy, &invocation.arguments),
            "search" => Self::search(&policy, &invocation.arguments),
            "edit_file" => self.edit_file(&policy, &invocation.arguments, &invocation),
            "write_file" => self.write_file(&policy, &invocation.arguments, &invocation),
            "run_command" => self.run_command(&policy, &invocation.arguments).await,
            "web_fetch" => Self::web_fetch(&invocation.arguments).await,
            "docs_lookup" => Self::docs_lookup(&invocation.arguments).await,
            "project_diagnostics" => {
                self.project_diagnostics(&policy, &invocation.arguments)
                    .await
            }
            "list_dir" => Self::list_dir(&policy, &invocation.arguments),
            "glob_files" => Self::glob_files(&policy, &invocation.arguments),
            "delete_file" => self.delete_file(&policy, &invocation.arguments, &invocation),
            "git_status" => {
                self.git_read(&policy, &invocation.arguments, "status")
                    .await
            }
            "git_diff" => self.git_read(&policy, &invocation.arguments, "diff").await,
            "git_log" => self.git_read(&policy, &invocation.arguments, "log").await,
            other => Err(CoreError::InvalidRequest(format!("unknown tool `{other}`"))),
        };
        match (result, plugin_note) {
            (Ok(output), Some(note)) => Ok(format!("{note}\n{output}")),
            (other, _) => other,
        }
    }
}

fn sandboxed_command(
    program: &str,
    args: &[String],
    workspace: &Path,
) -> Result<tokio::process::Command, CoreError> {
    #[cfg(target_os = "linux")]
    {
        let helper = std::env::var("FCODE_SANDBOX_HELPER")
            .ok()
            .map(PathBuf::from)
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(|parent| parent.join("fcode-daemon")))
            })
            .ok_or_else(|| {
                CoreError::Backend(
                    "sandbox helper is not available; shell fails closed".to_string(),
                )
            })?;
        if !helper.exists() {
            return Err(CoreError::Backend(
                "sandbox helper is not available; shell fails closed".to_string(),
            ));
        }
        let mut command = tokio::process::Command::new(helper);
        command
            .arg("sandbox-exec")
            .arg(workspace)
            .arg("--")
            .arg(program)
            .args(args);
        Ok(command)
    }
    #[cfg(not(target_os = "linux"))]
    {
        // Windows AppContainer/macOS Seatbelt are explicit future boundaries;
        // until they are wired, shell stays disabled on those hosts.
        let _ = (program, args, workspace);
        Err(CoreError::Backend(
            "OS sandbox is not available on this host; shell fails closed".to_string(),
        ))
    }
}

fn sanitize_environment(command: &mut tokio::process::Command, workspace: &Path) {
    let tmp = workspace.join(".fcode-tmp");
    let _ = std::fs::create_dir_all(&tmp);
    for (key, value) in std::env::vars() {
        let upper = key.to_ascii_uppercase();
        let sensitive = upper.contains("API_KEY")
            || upper.contains("TOKEN")
            || upper.contains("SECRET")
            || upper.contains("PASSWORD")
            || upper.contains("CREDENTIAL")
            || upper.ends_with("_KEY")
            || upper.contains("ACCESS_KEY")
            || upper.starts_with("GH_")
            || upper.starts_with("GIT_")
            || upper == "SSH_AUTH_SOCK"
            || upper.starts_with("OPENCODE");
        if sensitive {
            continue;
        }
        command.env(key, value);
    }
    command.env("TMPDIR", &tmp);
    command.env("TMP", &tmp);
    command.env("TEMP", &tmp);
    command.env("FCODE_SANDBOXED", "1");
    // A sandboxed command must not be able to read a credential-bearing global
    // git config; repository-local config still applies.
    command.env("GIT_CONFIG_GLOBAL", "/dev/null");
    command.env("GIT_CONFIG_NOSYSTEM", "1");
}

fn parse<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, CoreError> {
    serde_json::from_value(value.clone())
        .map_err(|error| CoreError::InvalidRequest(format!("invalid tool arguments: {error}")))
}

fn tools_error(error: fcode_tools::ToolsError) -> CoreError {
    CoreError::Backend(error.to_string())
}

fn bounded(mut text: String) -> String {
    truncate_utf8(&mut text, MAX_TOOL_OUTPUT);
    text
}

fn truncate_utf8(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("\n… output truncated");
}

async fn read_bounded<R: tokio::io::AsyncRead + Unpin>(mut reader: Option<R>) -> (Vec<u8>, bool) {
    let Some(reader) = reader.as_mut() else {
        return (Vec::new(), false);
    };
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let remaining = MAX_TOOL_OUTPUT.saturating_sub(kept.len());
                if remaining > 0 {
                    kept.extend_from_slice(&buffer[..read.min(remaining)]);
                }
                if read > remaining {
                    truncated = true;
                }
            }
        }
    }
    (kept, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fcode_protocol::{SessionId, TurnId};

    #[tokio::test]
    async fn read_only_sessions_cannot_write_or_shell() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("file.txt"), "old\n").expect("write");
        let registry = ReadOnlyRegistry::new();
        let session = SessionId::new();
        registry.mark(session);
        let dispatcher = WorkspaceDispatcher::new().with_read_only(registry);
        let invocation = ToolInvocation {
            session_id: session,
            cwd: dir.path().to_path_buf(),
            turn_id: TurnId::new(),
            call_id: fcode_protocol::ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: serde_json::json!({"path": "file.txt", "content": "new"}),
        };
        let error = dispatcher.dispatch(invocation).await.expect_err("denied");
        assert!(error.to_string().contains("read-only"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("file.txt")).expect("read"),
            "old\n"
        );
    }

    #[tokio::test]
    async fn read_file_and_search_remain_available_to_read_only_sessions() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("file.txt"), "hello old\n").expect("write");
        let registry = ReadOnlyRegistry::new();
        let session = SessionId::new();
        registry.mark(session);
        let dispatcher = WorkspaceDispatcher::new().with_read_only(registry);
        for (tool, arguments) in [
            ("read_file", serde_json::json!({"path": "file.txt"})),
            ("search", serde_json::json!({"query": "hello"})),
        ] {
            let invocation = ToolInvocation {
                session_id: session,
                cwd: dir.path().to_path_buf(),
                turn_id: TurnId::new(),
                call_id: fcode_protocol::ToolCallId::new(),
                tool: tool.to_string(),
                arguments,
            };
            dispatcher.dispatch(invocation).await.expect("allowed");
        }
    }
}

#[cfg(test)]
mod permission_tests {
    use super::*;
    use crate::permission::{PermissionMode, PermissionRegistry};
    use fcode_protocol::{SessionId, TurnId};

    fn invocation(session: SessionId, tool: &str) -> ToolInvocation {
        ToolInvocation {
            session_id: session,
            cwd: std::env::temp_dir(),
            turn_id: TurnId::new(),
            call_id: fcode_protocol::ToolCallId::new(),
            tool: tool.to_string(),
            arguments: serde_json::json!({"path": "file.txt", "content": "x"}),
        }
    }

    #[tokio::test]
    async fn plan_mode_denies_writes_and_shell_but_allows_reads() {
        let registry = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        registry.set(session, PermissionMode::Plan);
        let dispatcher = WorkspaceDispatcher::new().with_permissions(registry);
        for tool in [
            "write_file",
            "edit_file",
            "run_command",
            "project_diagnostics",
        ] {
            let error = dispatcher
                .dispatch(invocation(session, tool))
                .await
                .expect_err("denied");
            assert!(
                error.to_string().contains("denied"),
                "{tool}: unexpected {error}"
            );
        }
        let error = dispatcher
            .dispatch(invocation(session, "read_file"))
            .await
            .expect_err("missing file");
        assert!(!error.to_string().contains("denied in"), "{error}");
    }

    #[tokio::test]
    async fn plan_mode_denies_shell_until_swarm_auto_is_selected() {
        let registry = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        registry.set(session, PermissionMode::Plan);
        let dispatcher = WorkspaceDispatcher::new().with_permissions(registry);
        let error = dispatcher
            .dispatch(invocation(session, "run_command"))
            .await
            .expect_err("shell denied");
        assert!(error.to_string().contains("denied in plan"), "{error}");
    }
}
