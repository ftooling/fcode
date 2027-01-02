// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Bind the transport-agnostic swarm engine to real fcode sessions and git
//! worktrees.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use fcode_core::{EngineNotification, SessionEngine, StartSessionRequest, TurnStop};
use fcode_protocol::SessionEventKind;
use fcode_swarm::{
    SwarmAgentReply, SwarmAgentRequest, SwarmError, SwarmEventKind, SwarmSessionRunner,
    WorktreeLease, WorktreeProvider,
};
use fcode_tools::WorktreeManager;

use crate::permission::PermissionMode;
use crate::read_only::ReadOnlyRegistry;

/// Runner that executes every swarm agent in its own journaled fcode session.
#[derive(Clone)]
pub struct EngineSwarmRunner {
    engine: SessionEngine,
    read_only: ReadOnlyRegistry,
    permissions: Option<Arc<crate::permission::PermissionRegistry>>,
    plugins_json: PathBuf,
}

impl EngineSwarmRunner {
    /// Wrap a session engine.
    #[must_use]
    pub fn new(engine: SessionEngine, read_only: ReadOnlyRegistry) -> Self {
        Self {
            engine,
            read_only,
            permissions: None,
            plugins_json: crate::extensions::plugins_json_path(),
        }
    }

    /// Attach the daemon permission registry so worker sessions are explicit.
    #[must_use]
    pub fn with_permissions(
        mut self,
        permissions: Arc<crate::permission::PermissionRegistry>,
    ) -> Self {
        self.permissions = Some(permissions);
        self
    }

    /// Override the `plugins.json` path used for the global instruction toggle.
    #[must_use]
    pub fn with_plugins_json(mut self, path: impl Into<PathBuf>) -> Self {
        self.plugins_json = path.into();
        self
    }
}

#[async_trait]
impl SwarmSessionRunner for EngineSwarmRunner {
    async fn run_agent(&self, request: SwarmAgentRequest) -> Result<SwarmAgentReply, SwarmError> {
        let title = format!(
            "swarm {} · {}",
            request.role,
            request.goal.chars().take(48).collect::<String>()
        );
        let started = self
            .engine
            .start_session(StartSessionRequest {
                cwd: request.cwd.display().to_string(),
                model: request.model.clone(),
                title: Some(title),
                prompt: None,
                options: fcode_core::SessionOptions {
                    workspace_instructions: crate::extensions::default_workspace_instructions(
                        &self.plugins_json,
                    ),
                    ..fcode_core::SessionOptions::default()
                },
            })
            .await
            .map_err(|error| SwarmError::Agent(error.to_string()))?;
        let session_id = started.summary.id;
        if let Some(permissions) = &self.permissions {
            permissions.set(
                session_id,
                if request.role.writes() {
                    PermissionMode::SwarmAuto
                } else {
                    PermissionMode::Plan
                },
            );
        }
        if !request.role.writes() {
            self.read_only.mark(session_id);
        }

        let mut notifications = self.engine.subscribe();
        let events = request.events.clone();
        let agent_id = request.agent_id;
        let owned_session = session_id;
        struct AbortOnDrop(tokio::task::JoinHandle<()>);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }

        let forward = AbortOnDrop(tokio::spawn(async move {
            let mut tools: BTreeMap<fcode_protocol::ToolCallId, String> = BTreeMap::new();
            loop {
                match notifications.recv().await {
                    Ok(EngineNotification::Event(update))
                        if update.event.session_id == owned_session =>
                    {
                        project_tool_event(&events, agent_id, &update.event, &mut tools);
                    }
                    Ok(EngineNotification::EventBatch { events: batch, .. }) => {
                        for event in batch {
                            if event.session_id == owned_session {
                                project_tool_event(&events, agent_id, &event, &mut tools);
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }));

        let prompt = format!(
            "{}\n\nSwarm context:\n{}\n\nReturn a concise final report.",
            request.prompt, request.context
        );
        let outcome = self.engine.submit_prompt(session_id, prompt).await;
        drop(forward);

        match outcome {
            Ok(outcome) if matches!(outcome.stop, TurnStop::Completed | TurnStop::Paused) => {
                let mut events = Vec::new();
                let mut after = 0;
                loop {
                    let page = self
                        .engine
                        .events(session_id, after, 500)
                        .map_err(|error| SwarmError::Agent(error.to_string()))?;
                    if page.is_empty() {
                        break;
                    }
                    after = page.last().map_or(after, |event| event.seq);
                    let count = page.len();
                    events.extend(page);
                    if count < 500 {
                        break;
                    }
                }
                let mut requested: BTreeMap<fcode_protocol::ToolCallId, String> = BTreeMap::new();
                let mut touched = BTreeSet::new();
                let mut tool_count = 0usize;
                for event in &events {
                    match &event.kind {
                        SessionEventKind::ToolCallRequested {
                            call_id,
                            tool,
                            arguments,
                            ..
                        } => {
                            if matches!(tool.as_str(), "edit_file" | "write_file")
                                && let Some(path) =
                                    arguments.get("path").and_then(|value| value.as_str())
                            {
                                requested.insert(*call_id, logical_path(path, &request.cwd));
                            }
                        }
                        SessionEventKind::ToolCallCompleted { call_id, ok, .. } => {
                            tool_count += 1;
                            if *ok && let Some(path) = requested.remove(call_id) {
                                touched.insert(path);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(SwarmAgentReply {
                    text: outcome.assistant_text.unwrap_or_default(),
                    session_id: Some(session_id.to_string()),
                    touched_files: touched.into_iter().collect(),
                    tool_count,
                })
            }
            Ok(_) => {
                let _ = self
                    .engine
                    .end_session(session_id, fcode_protocol::EndReason::Cancelled);
                Err(SwarmError::Cancelled)
            }
            Err(error) => {
                let _ = self
                    .engine
                    .end_session(session_id, fcode_protocol::EndReason::Failed);
                Err(SwarmError::Agent(error.to_string()))
            }
        }
    }
}

fn project_tool_event(
    events: &fcode_swarm::EventSink,
    agent_id: fcode_swarm::AgentId,
    event: &fcode_protocol::SessionEvent,
    tools: &mut BTreeMap<fcode_protocol::ToolCallId, String>,
) {
    match &event.kind {
        SessionEventKind::ToolCallRequested {
            call_id,
            tool,
            arguments,
            ..
        } => {
            tools.insert(*call_id, tool.clone());
            events.emit(SwarmEventKind::ToolStarted {
                agent_id,
                tool: tool.clone(),
                summary: summarize(arguments),
            });
        }
        SessionEventKind::ToolCallCompleted {
            call_id,
            ok,
            duration_ms,
            ..
        } => {
            let tool = tools.remove(call_id).unwrap_or_else(|| "tool".to_string());
            events.emit(SwarmEventKind::ToolFinished {
                agent_id,
                tool,
                ok: *ok,
                duration_ms: *duration_ms,
            });
        }
        _ => {}
    }
}

fn summarize(arguments: &serde_json::Value) -> String {
    let mut text = arguments.to_string();
    if text.chars().count() > 160 {
        text = text.chars().take(160).collect::<String>();
        text.push('…');
    }
    text
}

fn logical_path(path: &str, workspace: &Path) -> String {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        candidate
            .strip_prefix(workspace)
            .map_or_else(|_| path.to_string(), |path| path.display().to_string())
    } else {
        path.to_string()
    }
}

/// Git worktree leases rooted at the swarm workspace.
#[derive(Debug, Clone)]
pub struct GitWorktrees {
    base: PathBuf,
}

impl GitWorktrees {
    /// Build a provider for a git repository.
    #[must_use]
    pub fn new(base: impl Into<PathBuf>) -> Self {
        Self { base: base.into() }
    }
}

impl WorktreeProvider for GitWorktrees {
    fn create(&self, name: &str) -> Result<Option<WorktreeLease>, SwarmError> {
        let manager = WorktreeManager::open(&self.base)
            .map_err(|error| SwarmError::Worktree(error.to_string()))?;
        let lease = manager
            .create(name, "HEAD")
            .map_err(|error| SwarmError::Worktree(error.to_string()))?;
        Ok(Some(WorktreeLease {
            path: lease.path,
            branch: lease.branch,
        }))
    }
}

/// Build a swarm engine with real sessions and optional worktrees.
///
/// # Errors
///
/// Never fails today; the signature keeps runtime construction explicit.
pub fn engine_for(
    engine: SessionEngine,
    hub: fcode_swarm::SwarmHub,
    read_only: ReadOnlyRegistry,
    permissions: Option<Arc<crate::permission::PermissionRegistry>>,
    config: fcode_swarm::SwarmConfig,
    worktrees: bool,
    cwd: &Path,
) -> Result<fcode_swarm::SwarmEngine, SwarmError> {
    engine_for_with_plugins(
        engine,
        hub,
        read_only,
        permissions,
        config,
        worktrees,
        cwd,
        &crate::extensions::plugins_json_path(),
    )
}

/// Build a swarm engine using an explicit `plugins.json` path for the global
/// instruction toggle.
///
/// # Errors
///
/// Never fails today; the signature keeps runtime construction explicit.
#[allow(clippy::too_many_arguments)]
pub fn engine_for_with_plugins(
    engine: SessionEngine,
    hub: fcode_swarm::SwarmHub,
    read_only: ReadOnlyRegistry,
    permissions: Option<Arc<crate::permission::PermissionRegistry>>,
    config: fcode_swarm::SwarmConfig,
    worktrees: bool,
    cwd: &Path,
    plugins_json: &Path,
) -> Result<fcode_swarm::SwarmEngine, SwarmError> {
    let mut runner = EngineSwarmRunner::new(engine, read_only).with_plugins_json(plugins_json);
    if let Some(permissions) = permissions {
        runner = runner.with_permissions(permissions);
    }
    let runner = Arc::new(runner);
    let mut config = config;
    config.use_worktrees = worktrees;
    let mut swarm = fcode_swarm::SwarmEngine::new(runner, config).with_hub(hub);
    if worktrees {
        swarm = swarm.with_worktrees(Arc::new(GitWorktrees::new(cwd)));
    }
    Ok(swarm)
}
