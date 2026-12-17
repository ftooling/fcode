// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Swarm event model and durable in-memory event sink.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Identifier for one swarm run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SwarmId(pub Uuid);

impl SwarmId {
    /// Generate a time-ordered id.
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }

    /// UUID value.
    #[must_use]
    pub fn as_uuid(&self) -> Uuid {
        self.0
    }
}

impl Default for SwarmId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for SwarmId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl std::str::FromStr for SwarmId {
    type Err = uuid::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self(Uuid::parse_str(value)?))
    }
}

/// Identifier for one swarm agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AgentId(pub Uuid);

impl AgentId {
    /// Generate a time-ordered id.
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for AgentId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for AgentId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl std::str::FromStr for AgentId {
    type Err = uuid::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self(Uuid::parse_str(value)?))
    }
}

/// Role of one swarm participant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    /// Owns the run.
    Orchestrator,
    /// Produces the plan.
    Planner,
    /// Cross-family reviewer of the plan and result.
    Critic,
    /// Architecture specialist.
    Architect,
    /// Implementation worker.
    Coder,
    /// Repository explorer.
    Scout,
    /// Code reviewer.
    Reviewer,
    /// Verification worker.
    Tester,
    /// Research worker.
    Researcher,
}

impl AgentRole {
    /// Stable label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::Planner => "planner",
            Self::Critic => "critic",
            Self::Architect => "architect",
            Self::Coder => "coder",
            Self::Scout => "scout",
            Self::Reviewer => "reviewer",
            Self::Tester => "tester",
            Self::Researcher => "researcher",
        }
    }

    /// Whether the role may write files.
    #[must_use]
    pub const fn writes(self) -> bool {
        matches!(self, Self::Coder | Self::Tester)
    }
}

impl std::fmt::Display for AgentRole {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for AgentRole {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "orchestrator" => Ok(Self::Orchestrator),
            "planner" | "plan" => Ok(Self::Planner),
            "critic" | "reviewer_critic" => Ok(Self::Critic),
            "architect" => Ok(Self::Architect),
            "coder" | "worker" | "implementer" => Ok(Self::Coder),
            "scout" | "explorer" => Ok(Self::Scout),
            "reviewer" => Ok(Self::Reviewer),
            "tester" | "test" => Ok(Self::Tester),
            "researcher" | "research" => Ok(Self::Researcher),
            other => Err(format!(
                "unknown agent role `{other}`; use orchestrator, planner, critic, architect, coder, scout, reviewer, tester, or researcher"
            )),
        }
    }
}

/// Lifecycle state of one agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    /// Identifier allocated, not started.
    Spawned,
    /// Running an inference or tool.
    Running,
    /// Waiting on a dependency or lock.
    Waiting,
    /// Finished successfully.
    Completed,
    /// Finished with an error or conflict.
    Failed,
    /// Stopped by the user.
    Cancelled,
}

/// One swarm event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmEvent {
    /// Monotonic sequence within the run.
    pub seq: u64,
    /// Run identifier.
    pub run_id: SwarmId,
    /// Event time.
    pub at: Timestamp,
    /// Payload.
    pub kind: SwarmEventKind,
}

/// Swarm event payloads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", content = "data")]
pub enum SwarmEventKind {
    /// The run accepted a goal.
    RunStarted {
        /// User goal.
        goal: String,
        /// Canonical workspace.
        cwd: String,
        /// Planner route.
        plan_model: String,
        /// Critic route.
        critic_model: String,
        /// Worker route.
        worker_model: String,
    },
    /// A participant was created.
    AgentSpawned {
        /// Agent id.
        agent_id: AgentId,
        /// Role.
        role: AgentRole,
        /// Provider/model route.
        model: String,
        /// Parent agent when not the orchestrator.
        parent: Option<AgentId>,
        /// Isolated worktree path, when one was leased.
        worktree: Option<String>,
    },
    /// A participant changed state.
    AgentStateChanged {
        /// Agent id.
        agent_id: AgentId,
        /// New state.
        state: AgentState,
        /// Short detail.
        detail: String,
    },
    /// A participant produced a user-visible message.
    AgentMessage {
        /// Sender.
        from: AgentId,
        /// Recipient, or broadcast.
        to: Option<AgentId>,
        /// Message text.
        text: String,
    },
    /// A worker started a tool.
    ToolStarted {
        /// Agent id.
        agent_id: AgentId,
        /// Tool name.
        tool: String,
        /// Bounded summary.
        summary: String,
    },
    /// A worker finished a tool.
    ToolFinished {
        /// Agent id.
        agent_id: AgentId,
        /// Tool name.
        tool: String,
        /// Whether it succeeded.
        ok: bool,
        /// Duration.
        duration_ms: u64,
    },
    /// A worker touched a logical repository path.
    FileTouched {
        /// Agent id.
        agent_id: AgentId,
        /// Repository-relative path.
        path: String,
        /// Whether the lock was acquired.
        locked: bool,
    },
    /// Two workers touched one path.
    ConflictDetected {
        /// Repository-relative path.
        path: String,
        /// Current holder.
        holder: AgentId,
        /// Challenger.
        challenger: AgentId,
    },
    /// The plan was proposed.
    PlanProposed {
        /// Raw structured plan text.
        text: String,
        /// Number of atomic tasks.
        tasks: usize,
    },
    /// An explicit, surfaced route change for a role.
    RouteChanged {
        /// Previous route.
        from: String,
        /// New route.
        to: String,
        /// Why the route changed.
        reason: String,
    },
    /// The cross-family critic reviewed the plan.
    CriticReviewed {
        /// Whether the plan is approved.
        approved: bool,
        /// Reviewer notes.
        notes: String,
    },
    /// A worker completed.
    AgentCompleted {
        /// Agent id.
        agent_id: AgentId,
        /// Whether it succeeded.
        ok: bool,
        /// Bounded summary.
        summary: String,
    },
    /// The run completed.
    RunCompleted {
        /// Whether every worker succeeded.
        ok: bool,
        /// Summary.
        summary: String,
        /// Worker count.
        workers: usize,
    },
    /// The run failed before completion.
    RunFailed {
        /// Human-readable failure.
        error: String,
    },
}

/// Broadcast sink with bounded replay history.
#[derive(Clone)]
pub struct EventSink {
    inner: Arc<SinkInner>,
}

struct SinkInner {
    run_id: SwarmId,
    tx: tokio::sync::broadcast::Sender<SwarmEvent>,
    state: Mutex<SinkState>,
}

struct SinkState {
    seq: u64,
    history: VecDeque<SwarmEvent>,
}

impl EventSink {
    /// Build a sink for one run.
    #[must_use]
    pub fn new(run_id: SwarmId, capacity: usize) -> Self {
        let (tx, _) = tokio::sync::broadcast::channel(capacity.max(16));
        Self {
            inner: Arc::new(SinkInner {
                run_id,
                tx,
                state: Mutex::new(SinkState {
                    seq: 0,
                    history: VecDeque::new(),
                }),
            }),
        }
    }

    /// Run id.
    #[must_use]
    pub fn run_id(&self) -> SwarmId {
        self.inner.run_id
    }

    /// Emit and retain one event.
    pub fn emit(&self, kind: SwarmEventKind) -> SwarmEvent {
        // Sequence assignment, history insertion, and broadcast publication
        // must be one critical section. Otherwise concurrent agents can publish
        // sequence N+1 before N and SSE clients drop the late event.
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.seq = state.seq.saturating_add(1);
        let event = SwarmEvent {
            seq: state.seq,
            run_id: self.inner.run_id,
            at: Timestamp::now(),
            kind,
        };
        state.history.push_back(event.clone());
        while state.history.len() > 2048 {
            state.history.pop_front();
        }
        let _ = self.inner.tx.send(event.clone());
        event
    }

    /// Subscribe to new events.
    #[must_use]
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<SwarmEvent> {
        self.inner.tx.subscribe()
    }

    /// Current replay history.
    #[must_use]
    pub fn history(&self) -> Vec<SwarmEvent> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .history
            .iter()
            .cloned()
            .collect()
    }
}
