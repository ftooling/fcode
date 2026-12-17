// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Event-driven swarm orchestrator.
//!
//! Flow: orchestrator -> plan agent -> cross-family critic -> parallel workers.
//! A plan is rejected when the critic does not explicitly approve it. Workers
//! run in isolated git worktrees when a [`WorktreeProvider`] is supplied, and
//! every logical file claim flows through the [`FileLockBus`]. A worker that
//! collides with another worker fails instead of overwriting its output.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::event::{
    AgentId, AgentRole, AgentState, EventSink, SwarmEvent, SwarmEventKind, SwarmId,
};
use crate::locks::{FileLockBus, LockOutcome};

/// Swarm failure.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SwarmError {
    /// A model/session runner failed.
    #[error("swarm agent failed: {0}")]
    Agent(String),
    /// The plan was not valid structured data.
    #[error("invalid plan: {0}")]
    InvalidPlan(String),
    /// The cross-family critic rejected the plan.
    #[error("critic rejected the plan: {0}")]
    Rejected(String),
    /// Worktree creation or cleanup failed.
    #[error("worktree error: {0}")]
    Worktree(String),
    /// The run was cancelled.
    #[error("swarm run cancelled")]
    Cancelled,
}

/// One agent invocation.
#[derive(Clone)]
pub struct SwarmAgentRequest {
    /// Run id.
    pub run_id: SwarmId,
    /// Agent id.
    pub agent_id: AgentId,
    /// Role.
    pub role: AgentRole,
    /// Provider/model route.
    pub model: String,
    /// Workspace (or worktree) the agent may edit.
    pub cwd: PathBuf,
    /// User goal.
    pub goal: String,
    /// Role-specific prompt.
    pub prompt: String,
    /// Shared plan/critic context.
    pub context: String,
    /// Event sink for live tool/file events.
    pub events: EventSink,
}

impl std::fmt::Debug for SwarmAgentRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SwarmAgentRequest")
            .field("run_id", &self.run_id)
            .field("agent_id", &self.agent_id)
            .field("role", &self.role)
            .field("model", &self.model)
            .field("cwd", &self.cwd)
            .finish_non_exhaustive()
    }
}

/// One agent answer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SwarmAgentReply {
    /// Assistant text.
    pub text: String,
    /// Journaled worker session id, when the runner uses a real engine.
    pub session_id: Option<String>,
    /// Logical repository paths the agent wrote.
    pub touched_files: Vec<String>,
    /// Number of tools executed.
    pub tool_count: usize,
}

/// Boundary between the orchestrator and the real agent runtime.
#[async_trait]
pub trait SwarmSessionRunner: Send + Sync + 'static {
    /// Run one agent to completion.
    ///
    /// # Errors
    ///
    /// Returns [`SwarmError::Agent`] when the engine or provider fails.
    async fn run_agent(&self, request: SwarmAgentRequest) -> Result<SwarmAgentReply, SwarmError>;
}

/// One isolated worktree lease.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeLease {
    /// Absolute worktree path.
    pub path: PathBuf,
    /// Branch name.
    pub branch: String,
}

/// Optional worktree isolation boundary.
pub trait WorktreeProvider: Send + Sync {
    /// Create one isolated worktree.
    ///
    /// # Errors
    ///
    /// Returns [`SwarmError::Worktree`] when git rejects the lease.
    fn create(&self, name: &str) -> Result<Option<WorktreeLease>, SwarmError>;
}

/// No worktree isolation (tests, non-git workspaces).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoWorktrees;

impl WorktreeProvider for NoWorktrees {
    fn create(&self, _name: &str) -> Result<Option<WorktreeLease>, SwarmError> {
        Ok(None)
    }
}

/// Swarm limits and explicit routes.
#[derive(Debug, Clone)]
pub struct SwarmConfig {
    /// Plan route.
    pub plan_model: String,
    /// Cross-family critic route.
    pub critic_model: String,
    /// Explicit critic fallback, used only when the primary critic fails and
    /// always surfaced as a `RouteChanged` event.
    pub critic_fallback: Option<String>,
    /// Worker route.
    pub worker_model: String,
    /// Maximum concurrent workers.
    pub max_parallel: usize,
    /// Maximum tasks accepted from the plan.
    pub max_tasks: usize,
    /// Whether workers receive isolated git worktrees.
    pub use_worktrees: bool,
}

impl Default for SwarmConfig {
    fn default() -> Self {
        Self {
            plan_model: String::new(),
            critic_model: String::new(),
            critic_fallback: None,
            worker_model: String::new(),
            max_parallel: 2,
            max_tasks: 8,
            use_worktrees: true,
        }
    }
}

/// One planned task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedTask {
    /// Stable task id.
    pub id: String,
    /// Role.
    pub role: AgentRole,
    /// Objective.
    pub task: String,
    /// Declared logical write paths.
    pub write_paths: Vec<String>,
}

/// One worker outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerReport {
    /// Agent id.
    pub agent_id: AgentId,
    /// Role.
    pub role: AgentRole,
    /// Whether it completed without a conflict or error.
    pub ok: bool,
    /// Final summary.
    pub summary: String,
    /// Worktree path.
    pub worktree: Option<String>,
    /// Worker session id.
    pub session_id: Option<String>,
    /// Logical files written.
    pub touched_files: Vec<String>,
}

/// Final run report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmReport {
    /// Run id.
    pub run_id: SwarmId,
    /// User goal.
    pub goal: String,
    /// Plan text.
    pub plan: String,
    /// Critic notes.
    pub critic_notes: String,
    /// Worker outcomes.
    pub workers: Vec<WorkerReport>,
    /// Whether every worker succeeded.
    pub ok: bool,
    /// Number of emitted events.
    pub events: usize,
}

/// Run status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Currently executing.
    Running,
    /// Completed successfully.
    Completed,
    /// Failed or vetoed.
    Failed,
    /// Cancelled.
    Cancelled,
}

/// One run view for HTTP/SSE/desktop clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmRunView {
    /// Run id.
    pub id: SwarmId,
    /// Goal.
    pub goal: String,
    /// Workspace.
    pub cwd: String,
    /// Status.
    pub status: RunStatus,
    /// Start time.
    pub started_at: Timestamp,
    /// Replayable events.
    pub events: Vec<SwarmEvent>,
}

/// One run summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmRunSummary {
    /// Run id.
    pub id: SwarmId,
    /// Goal.
    pub goal: String,
    /// Workspace.
    pub cwd: String,
    /// Status.
    pub status: RunStatus,
    /// Start time.
    pub started_at: Timestamp,
    /// Event count.
    pub event_count: usize,
}

#[derive(Clone)]
struct RunRecord {
    goal: String,
    cwd: String,
    started_at: Timestamp,
    status: Arc<Mutex<RunStatus>>,
    events: EventSink,
}

/// Shared registry for daemon clients.
#[derive(Clone, Default)]
pub struct SwarmHub {
    runs: Arc<RwLock<BTreeMap<SwarmId, RunRecord>>>,
}

impl SwarmHub {
    /// Empty hub.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a run and return its event sink.
    #[must_use]
    pub fn register(&self, goal: &str, cwd: &Path) -> (SwarmId, EventSink) {
        let id = SwarmId::new();
        let events = EventSink::new(id, 512);
        let record = RunRecord {
            goal: goal.to_string(),
            cwd: cwd.display().to_string(),
            started_at: Timestamp::now(),
            status: Arc::new(Mutex::new(RunStatus::Running)),
            events: events.clone(),
        };
        let mut runs = self
            .runs
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        runs.insert(id, record);
        while runs.len() > 64 {
            let finished = runs.iter().find_map(|(id, record)| {
                let status = *record
                    .status
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (status != RunStatus::Running).then_some(*id)
            });
            let Some(oldest) = finished else {
                break;
            };
            runs.remove(&oldest);
        }
        (id, events)
    }

    /// Finish a run.
    pub fn finish(&self, id: SwarmId, status: RunStatus) {
        if let Some(record) = self
            .runs
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&id)
        {
            *record
                .status
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = status;
        }
    }

    /// Read one run with replay history.
    #[must_use]
    pub fn get(&self, id: SwarmId) -> Option<SwarmRunView> {
        let runs = self
            .runs
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let record = runs.get(&id)?;
        Some(SwarmRunView {
            id,
            goal: record.goal.clone(),
            cwd: record.cwd.clone(),
            status: *record
                .status
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            started_at: record.started_at,
            events: record.events.history(),
        })
    }

    /// List runs, newest first.
    #[must_use]
    pub fn list(&self) -> Vec<SwarmRunSummary> {
        let runs = self
            .runs
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = runs
            .iter()
            .map(|(id, record)| SwarmRunSummary {
                id: *id,
                goal: record.goal.clone(),
                cwd: record.cwd.clone(),
                status: *record
                    .status
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
                started_at: record.started_at,
                event_count: record.events.history().len(),
            })
            .collect::<Vec<_>>();
        out.sort_by_key(|summary| std::cmp::Reverse(summary.started_at));
        out
    }

    /// Subscribe to one run's live events.
    #[must_use]
    pub fn subscribe(&self, id: SwarmId) -> Option<tokio::sync::broadcast::Receiver<SwarmEvent>> {
        self.runs
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&id)
            .map(|record| record.events.subscribe())
    }
}

/// Swarm engine.
pub struct SwarmEngine {
    runner: Arc<dyn SwarmSessionRunner>,
    worktrees: Arc<dyn WorktreeProvider>,
    config: SwarmConfig,
    hub: SwarmHub,
    locks: FileLockBus,
}

impl SwarmEngine {
    /// Build an engine without worktree isolation.
    #[must_use]
    pub fn new(runner: Arc<dyn SwarmSessionRunner>, config: SwarmConfig) -> Self {
        Self {
            runner,
            worktrees: Arc::new(NoWorktrees),
            config,
            hub: SwarmHub::new(),
            locks: FileLockBus::new(),
        }
    }

    /// Attach a worktree provider.
    #[must_use]
    pub fn with_worktrees(mut self, provider: Arc<dyn WorktreeProvider>) -> Self {
        self.worktrees = provider;
        self
    }

    /// Share a hub with the daemon state.
    #[must_use]
    pub fn with_hub(mut self, hub: SwarmHub) -> Self {
        self.hub = hub;
        self
    }

    /// Hub accessor.
    #[must_use]
    pub fn hub(&self) -> SwarmHub {
        self.hub.clone()
    }

    /// Run one goal end to end.
    ///
    /// # Errors
    ///
    /// Returns a plan, critic, worktree, or agent failure. Every failure is also
    /// emitted as a terminal event.
    pub async fn run(&self, goal: &str, cwd: &Path) -> Result<SwarmReport, SwarmError> {
        let (run_id, events) = self.hub.register(goal, cwd);
        self.run_registered(run_id, events, goal, cwd).await
    }

    /// Start a run in the background and return its id immediately.
    #[must_use]
    pub fn start(
        self: &Arc<Self>,
        goal: impl Into<String>,
        cwd: PathBuf,
    ) -> (
        SwarmId,
        tokio::task::JoinHandle<Result<SwarmReport, SwarmError>>,
    ) {
        let goal = goal.into();
        let (run_id, events) = self.hub.register(&goal, &cwd);
        let engine = Arc::clone(self);
        let handle =
            tokio::spawn(async move { engine.run_registered(run_id, events, &goal, &cwd).await });
        (run_id, handle)
    }

    async fn run_registered(
        &self,
        run_id: SwarmId,
        events: EventSink,
        goal: &str,
        cwd: &Path,
    ) -> Result<SwarmReport, SwarmError> {
        if goal.trim().is_empty() {
            events.emit(SwarmEventKind::RunFailed {
                error: "goal must not be empty".to_string(),
            });
            self.hub.finish(run_id, RunStatus::Failed);
            return Err(SwarmError::Agent("goal must not be empty".to_string()));
        }
        if self.config.max_parallel == 0 || self.config.max_tasks == 0 {
            events.emit(SwarmEventKind::RunFailed {
                error: "swarm limits must be greater than zero".to_string(),
            });
            self.hub.finish(run_id, RunStatus::Failed);
            return Err(SwarmError::Agent(
                "swarm limits must be greater than zero".to_string(),
            ));
        }
        events.emit(SwarmEventKind::RunStarted {
            goal: goal.to_string(),
            cwd: cwd.display().to_string(),
            plan_model: self.config.plan_model.clone(),
            critic_model: self.config.critic_model.clone(),
            worker_model: self.config.worker_model.clone(),
        });
        let orchestrator = AgentId::new();
        events.emit(SwarmEventKind::AgentSpawned {
            agent_id: orchestrator,
            role: AgentRole::Orchestrator,
            model: "fcode/swarm".to_string(),
            parent: None,
            worktree: None,
        });
        events.emit(SwarmEventKind::AgentStateChanged {
            agent_id: orchestrator,
            state: AgentState::Running,
            detail: "decomposing the goal".to_string(),
        });

        struct HubFinishGuard<'a> {
            hub: &'a SwarmHub,
            run_id: SwarmId,
            finished: bool,
        }
        impl Drop for HubFinishGuard<'_> {
            fn drop(&mut self) {
                if !self.finished {
                    self.hub.finish(self.run_id, RunStatus::Failed);
                }
            }
        }
        let mut hub_guard = HubFinishGuard {
            hub: &self.hub,
            run_id,
            finished: false,
        };

        let result = self
            .run_plan_critic_workers(goal, cwd, run_id, &events, orchestrator)
            .await;
        match result {
            Ok(report) => {
                let failed = report.workers.iter().filter(|worker| !worker.ok).count();
                events.emit(SwarmEventKind::AgentCompleted {
                    agent_id: orchestrator,
                    ok: report.ok,
                    summary: format!("run finished · {failed} failed worker(s)"),
                });
                events.emit(SwarmEventKind::AgentStateChanged {
                    agent_id: orchestrator,
                    state: if report.ok {
                        AgentState::Completed
                    } else {
                        AgentState::Failed
                    },
                    detail: "run finished".to_string(),
                });
                events.emit(SwarmEventKind::RunCompleted {
                    ok: report.ok,
                    summary: format!(
                        "{} worker(s) · {} failed · critic approved",
                        report.workers.len(),
                        failed
                    ),
                    workers: report.workers.len(),
                });
                hub_guard.finished = true;
                self.hub.finish(
                    run_id,
                    if report.ok {
                        RunStatus::Completed
                    } else {
                        RunStatus::Failed
                    },
                );
                Ok(report)
            }
            Err(error) => {
                events.emit(SwarmEventKind::AgentStateChanged {
                    agent_id: orchestrator,
                    state: AgentState::Failed,
                    detail: error.to_string(),
                });
                events.emit(SwarmEventKind::RunFailed {
                    error: error.to_string(),
                });
                hub_guard.finished = true;
                self.hub.finish(run_id, RunStatus::Failed);
                Err(error)
            }
        }
    }

    async fn run_plan_critic_workers(
        &self,
        goal: &str,
        cwd: &Path,
        run_id: SwarmId,
        events: &EventSink,
        orchestrator: AgentId,
    ) -> Result<SwarmReport, SwarmError> {
        let plan_agent = AgentId::new();
        events.emit(SwarmEventKind::AgentSpawned {
            agent_id: plan_agent,
            role: AgentRole::Planner,
            model: self.config.plan_model.clone(),
            parent: Some(orchestrator),
            worktree: None,
        });
        let plan_reply = self
            .call_agent(SwarmAgentRequest {
                run_id,
                agent_id: plan_agent,
                role: AgentRole::Planner,
                model: self.config.plan_model.clone(),
                cwd: cwd.to_path_buf(),
                goal: goal.to_string(),
                prompt: plan_prompt(goal, self.config.max_tasks),
                context: String::new(),
                events: events.clone(),
            })
            .await?;
        let tasks = parse_plan(&plan_reply.text, self.config.max_tasks)?;
        events.emit(SwarmEventKind::PlanProposed {
            text: plan_reply.text.clone(),
            tasks: tasks.len(),
        });
        events.emit(SwarmEventKind::AgentMessage {
            from: plan_agent,
            to: None,
            text: plan_reply.text.clone(),
        });

        let critic_agent = AgentId::new();
        events.emit(SwarmEventKind::AgentSpawned {
            agent_id: critic_agent,
            role: AgentRole::Critic,
            model: self.config.critic_model.clone(),
            parent: Some(orchestrator),
            worktree: None,
        });
        let critic_request = SwarmAgentRequest {
            run_id,
            agent_id: critic_agent,
            role: AgentRole::Critic,
            model: self.config.critic_model.clone(),
            cwd: cwd.to_path_buf(),
            goal: goal.to_string(),
            prompt: critic_prompt(goal, &plan_reply.text),
            context: plan_reply.text.clone(),
            events: events.clone(),
        };
        let critic_reply = match self.call_agent(critic_request.clone()).await {
            Ok(reply) => reply,
            Err(error) => match &self.config.critic_fallback {
                Some(fallback) => {
                    events.emit(SwarmEventKind::RouteChanged {
                        from: self.config.critic_model.clone(),
                        to: fallback.clone(),
                        reason: error.to_string(),
                    });
                    let mut fallback_request = critic_request;
                    fallback_request.model = fallback.clone();
                    self.call_agent(fallback_request).await?
                }
                None => return Err(error),
            },
        };
        let (approved, notes) = parse_critic(&critic_reply.text);
        events.emit(SwarmEventKind::CriticReviewed {
            approved,
            notes: notes.clone(),
        });
        if !approved {
            return Err(SwarmError::Rejected(notes));
        }
        events.emit(SwarmEventKind::AgentMessage {
            from: critic_agent,
            to: Some(plan_agent),
            text: format!("plan approved: {notes}"),
        });

        // Shared-workspace workers are serialized: a post-execution conflict
        // cannot undo a write, so only isolated worktrees may run in parallel.
        let effective_parallel = if self.config.use_worktrees {
            self.config.max_parallel
        } else {
            1
        };
        let semaphore = Arc::new(Semaphore::new(effective_parallel));
        let mut join = JoinSet::new();
        let mut prepared = Vec::new();
        for (index, task) in tasks.iter().enumerate() {
            let lease = if self.config.use_worktrees {
                self.worktrees
                    .create(&format!("{}-{}-{}", run_id, task.role.as_str(), index))?
            } else {
                None
            };
            let agent_id = AgentId::new();
            let worktree = lease.as_ref().map(|lease| lease.path.display().to_string());
            events.emit(SwarmEventKind::AgentSpawned {
                agent_id,
                role: task.role,
                model: self.config.worker_model.clone(),
                parent: Some(orchestrator),
                worktree: worktree.clone(),
            });
            prepared.push((task.clone(), lease, agent_id, worktree));
        }
        let worker_ids = prepared
            .iter()
            .map(|(_, _, agent_id, _)| *agent_id)
            .collect::<Vec<_>>();
        struct ClaimReleaseGuard<'a> {
            locks: &'a FileLockBus,
            worker_ids: &'a [AgentId],
        }
        impl Drop for ClaimReleaseGuard<'_> {
            fn drop(&mut self) {
                for agent_id in self.worker_ids {
                    self.locks.release_agent(*agent_id);
                }
            }
        }
        let _claim_guard = ClaimReleaseGuard {
            locks: &self.locks,
            worker_ids: &worker_ids,
        };
        for (task, lease, agent_id, worktree) in prepared {
            let worker_cwd = lease
                .as_ref()
                .map(|lease| lease.path.clone())
                .unwrap_or_else(|| cwd.to_path_buf());
            let run = self.runner.clone();
            let events = events.clone();
            let locks = self.locks.clone();
            let goal = goal.to_string();
            let plan_text = plan_reply.text.clone();
            let critic_notes = notes.clone();
            let model = self.config.worker_model.clone();
            let semaphore = Arc::clone(&semaphore);
            join.spawn(async move {
                let _permit = match semaphore.acquire_owned().await {
                    Ok(permit) => permit,
                    Err(_) => {
                        return (
                            agent_id,
                            Err(SwarmError::Agent("worker semaphore closed".to_string())),
                        );
                    }
                };
                let result = run_worker(
                    run,
                    SwarmAgentRequest {
                        run_id,
                        agent_id,
                        role: task.role,
                        model,
                        cwd: worker_cwd.clone(),
                        goal,
                        prompt: worker_prompt(&task, &plan_text, &critic_notes),
                        context: plan_text,
                        events: events.clone(),
                    },
                    &task,
                    &locks,
                    &events,
                    worktree,
                )
                .await;
                (agent_id, result)
            });
        }
        let mut workers = Vec::new();
        let mut all_ok = true;
        while let Some(joined) = join.join_next().await {
            match joined {
                Ok((_, Ok(report))) => {
                    all_ok &= report.ok;
                    workers.push(report);
                }
                Ok((agent_id, Err(error))) => {
                    all_ok = false;
                    workers.push(WorkerReport {
                        agent_id,
                        role: AgentRole::Coder,
                        ok: false,
                        summary: error.to_string(),
                        worktree: None,
                        session_id: None,
                        touched_files: Vec::new(),
                    });
                }
                Err(error) => {
                    all_ok = false;
                    workers.push(WorkerReport {
                        agent_id: AgentId::new(),
                        role: AgentRole::Coder,
                        ok: false,
                        summary: format!("worker task failed: {error}"),
                        worktree: None,
                        session_id: None,
                        touched_files: Vec::new(),
                    });
                }
            }
        }

        Ok(SwarmReport {
            run_id,
            goal: goal.to_string(),
            plan: plan_reply.text,
            critic_notes: notes,
            workers,
            ok: all_ok,
            events: events.history().len(),
        })
    }

    async fn call_agent(&self, request: SwarmAgentRequest) -> Result<SwarmAgentReply, SwarmError> {
        let agent_id = request.agent_id;
        let events = request.events.clone();
        events.emit(SwarmEventKind::AgentStateChanged {
            agent_id,
            state: AgentState::Running,
            detail: "inference".to_string(),
        });
        let reply = self.runner.run_agent(request).await;
        match &reply {
            Ok(reply) => {
                events.emit(SwarmEventKind::AgentStateChanged {
                    agent_id,
                    state: AgentState::Completed,
                    detail: format!("{} tool(s)", reply.tool_count),
                });
            }
            Err(error) => {
                events.emit(SwarmEventKind::AgentStateChanged {
                    agent_id,
                    state: AgentState::Failed,
                    detail: error.to_string(),
                });
            }
        }
        reply
    }
}

async fn run_worker(
    runner: Arc<dyn SwarmSessionRunner>,
    request: SwarmAgentRequest,
    task: &PlannedTask,
    locks: &FileLockBus,
    events: &EventSink,
    worktree: Option<String>,
) -> Result<WorkerReport, SwarmError> {
    let agent_id = request.agent_id;
    for path in &task.write_paths {
        match locks.touch(path.clone(), agent_id) {
            LockOutcome::Acquired => {
                events.emit(SwarmEventKind::FileTouched {
                    agent_id,
                    path: path.clone(),
                    locked: true,
                });
            }
            LockOutcome::Conflict(holder) => {
                events.emit(SwarmEventKind::ConflictDetected {
                    path: path.clone(),
                    holder,
                    challenger: agent_id,
                });
                events.emit(SwarmEventKind::AgentStateChanged {
                    agent_id,
                    state: AgentState::Failed,
                    detail: format!("file claim conflict on {path}"),
                });
                events.emit(SwarmEventKind::AgentCompleted {
                    agent_id,
                    ok: false,
                    summary: format!("file claim conflict on {path}"),
                });
                return Ok(WorkerReport {
                    agent_id,
                    role: task.role,
                    ok: false,
                    summary: format!("file claim conflict on {path}"),
                    worktree,
                    session_id: None,
                    touched_files: Vec::new(),
                });
            }
        }
    }
    events.emit(SwarmEventKind::AgentStateChanged {
        agent_id,
        state: AgentState::Running,
        detail: task.task.clone(),
    });
    let started = std::time::Instant::now();
    let reply = runner.run_agent(request).await;
    match reply {
        Ok(reply) => {
            let mut conflict = None;
            for path in &reply.touched_files {
                match locks.touch(path.clone(), agent_id) {
                    LockOutcome::Acquired => {
                        events.emit(SwarmEventKind::FileTouched {
                            agent_id,
                            path: path.clone(),
                            locked: true,
                        });
                    }
                    LockOutcome::Conflict(holder) => {
                        conflict = Some((path.clone(), holder));
                        events.emit(SwarmEventKind::ConflictDetected {
                            path: path.clone(),
                            holder,
                            challenger: agent_id,
                        });
                    }
                }
            }
            let ok = conflict.is_none();
            let summary = match &conflict {
                Some((path, holder)) => {
                    format!("conflict on {path}; already held by {holder}")
                }
                None => bounded(&reply.text),
            };
            events.emit(SwarmEventKind::ToolFinished {
                agent_id,
                tool: "agent".to_string(),
                ok,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
            events.emit(SwarmEventKind::AgentCompleted {
                agent_id,
                ok,
                summary: summary.clone(),
            });
            events.emit(SwarmEventKind::AgentStateChanged {
                agent_id,
                state: if ok {
                    AgentState::Completed
                } else {
                    AgentState::Failed
                },
                detail: summary.clone(),
            });
            Ok(WorkerReport {
                agent_id,
                role: task.role,
                ok,
                summary,
                worktree,
                session_id: reply.session_id,
                touched_files: reply.touched_files,
            })
        }
        Err(error) => {
            events.emit(SwarmEventKind::AgentCompleted {
                agent_id,
                ok: false,
                summary: error.to_string(),
            });
            events.emit(SwarmEventKind::AgentStateChanged {
                agent_id,
                state: AgentState::Failed,
                detail: error.to_string(),
            });
            Ok(WorkerReport {
                agent_id,
                role: task.role,
                ok: false,
                summary: error.to_string(),
                worktree,
                session_id: None,
                touched_files: Vec::new(),
            })
        }
    }
}

fn plan_prompt(goal: &str, max_tasks: usize) -> String {
    format!(
        "You are the PLAN agent for fcode. Decompose the goal into at most {max_tasks} atomic \
tasks. Return ONLY a JSON array (no prose, no code fence). Each element must have: \
\"role\" (architect, coder, scout, reviewer, tester, or researcher), \"task\" (one concrete \
objective), and \"write_paths\" (repository-relative paths the task will write; [] for read-only \
roles). Tasks must have disjoint write_paths. The goal is:\n{goal}"
    )
}

fn critic_prompt(goal: &str, plan: &str) -> String {
    format!(
        "You are the cross-family CRITIC. Review the plan for correctness, safety, missing \
verification, and overlapping write paths. Return ONLY a JSON object with \"verdict\" \
(either \"approve\" or \"revise\") and \"notes\" (one paragraph). Approve only if the plan can \
be executed safely. Goal:\n{goal}\n\nPlan:\n{plan}"
    )
}

fn worker_prompt(task: &PlannedTask, plan: &str, critic_notes: &str) -> String {
    format!(
        "You are the {} worker in an fcode swarm. Complete exactly this task:\n{}\n\nDeclared \
write paths: {}\n\nFull swarm plan:\n{}\n\nCritic notes:\n{}\n\nUse the tools, keep the diff \
minimal, and run relevant verification. Report what you changed and the verification evidence.",
        task.role,
        task.task,
        if task.write_paths.is_empty() {
            "(none; read-only)".to_string()
        } else {
            task.write_paths.join(", ")
        },
        plan,
        critic_notes
    )
}

fn parse_plan(text: &str, max_tasks: usize) -> Result<Vec<PlannedTask>, SwarmError> {
    let json = extract(text, '[', ']')
        .ok_or_else(|| SwarmError::InvalidPlan("plan did not contain a JSON array".to_string()))?;
    #[derive(Deserialize)]
    struct RawTask {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        role: Option<String>,
        task: String,
        #[serde(default)]
        write_paths: Vec<String>,
    }
    let raw: Vec<RawTask> = serde_json::from_str(json)
        .map_err(|error| SwarmError::InvalidPlan(format!("plan JSON: {error}")))?;
    if raw.is_empty() {
        return Err(SwarmError::InvalidPlan("plan is empty".to_string()));
    }
    if raw.len() > max_tasks {
        return Err(SwarmError::InvalidPlan(format!(
            "plan has {} tasks, limit is {max_tasks}",
            raw.len()
        )));
    }
    let mut tasks = Vec::new();
    for (index, raw) in raw.into_iter().enumerate() {
        if raw.task.trim().is_empty() {
            return Err(SwarmError::InvalidPlan(format!(
                "task {index} has no objective"
            )));
        }
        let role = raw
            .role
            .as_deref()
            .unwrap_or("coder")
            .parse::<AgentRole>()
            .map_err(SwarmError::InvalidPlan)?;
        tasks.push(PlannedTask {
            id: raw.id.unwrap_or_else(|| format!("task-{}", index + 1)),
            role,
            task: raw.task,
            write_paths: raw.write_paths,
        });
    }
    Ok(tasks)
}

fn parse_critic(text: &str) -> (bool, String) {
    let Some(json) = extract(text, '{', '}') else {
        return (false, "critic did not return a JSON verdict".to_string());
    };
    #[derive(Deserialize)]
    struct Verdict {
        #[serde(default)]
        verdict: String,
        #[serde(default)]
        notes: String,
    }
    match serde_json::from_str::<Verdict>(json) {
        Ok(verdict) => (
            verdict.verdict.eq_ignore_ascii_case("approve"),
            if verdict.notes.is_empty() {
                format!("verdict: {}", verdict.verdict)
            } else {
                verdict.notes
            },
        ),
        Err(error) => (false, format!("critic verdict JSON: {error}")),
    }
}

fn extract(text: &str, open: char, close: char) -> Option<&str> {
    let start = text.find(open)?;
    let end = text.rfind(close)?;
    if end <= start {
        return None;
    }
    Some(&text[start..=end])
}

fn bounded(text: &str) -> String {
    let mut summary = text.trim().to_string();
    if summary.chars().count() > 2000 {
        summary = summary.chars().take(2000).collect::<String>();
        summary.push('…');
    }
    summary
}

/// A short pause used by callers that need to let the event stream drain.
pub async fn drain_pause() {
    tokio::time::sleep(Duration::from_millis(5)).await;
}
