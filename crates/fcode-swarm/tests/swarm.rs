// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Swarm orchestrator integration tests with a scripted runner.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use fcode_swarm::{
    AgentRole, SwarmAgentReply, SwarmAgentRequest, SwarmConfig, SwarmEngine, SwarmError,
    SwarmEventKind, SwarmSessionRunner,
};

struct ScriptedRunner {
    plan: String,
    verdict: String,
    active: AtomicUsize,
    max_active: AtomicUsize,
}

impl ScriptedRunner {
    fn new(plan: &str, verdict: &str) -> Arc<Self> {
        Arc::new(Self {
            plan: plan.to_string(),
            verdict: verdict.to_string(),
            active: AtomicUsize::new(0),
            max_active: AtomicUsize::new(0),
        })
    }
}

#[async_trait]
impl SwarmSessionRunner for ScriptedRunner {
    async fn run_agent(&self, request: SwarmAgentRequest) -> Result<SwarmAgentReply, SwarmError> {
        match request.role {
            AgentRole::Planner => Ok(SwarmAgentReply {
                text: self.plan.clone(),
                session_id: Some("plan-session".to_string()),
                touched_files: Vec::new(),
                tool_count: 0,
            }),
            AgentRole::Critic => Ok(SwarmAgentReply {
                text: self.verdict.clone(),
                session_id: Some("critic-session".to_string()),
                touched_files: Vec::new(),
                tool_count: 0,
            }),
            _ => {
                let current = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_active.fetch_max(current, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(40)).await;
                self.active.fetch_sub(1, Ordering::SeqCst);
                let touched = if request.prompt.contains("shared") {
                    vec!["src/shared.rs".to_string()]
                } else {
                    vec![format!("src/{}.rs", request.agent_id)]
                };
                Ok(SwarmAgentReply {
                    text: format!("finished {}", request.role),
                    session_id: Some(request.agent_id.to_string()),
                    touched_files: touched,
                    tool_count: 2,
                })
            }
        }
    }
}

fn test_config() -> SwarmConfig {
    SwarmConfig {
        plan_model: "mock-beta/model-planner".to_string(),
        critic_model: "mock-gamma/model-critic".to_string(),
        critic_fallback: Some("mock-alpha/model-fast".to_string()),
        worker_model: "mock-alpha/model-coder".to_string(),
        max_parallel: 2,
        max_tasks: 8,
        use_worktrees: false,
    }
}

#[tokio::test]
async fn plan_critic_and_parallel_workers_detect_conflicts() {
    let plan = r#"[
        {"role":"coder","task":"write the shared module","write_paths":["src/shared.rs"]},
        {"role":"coder","task":"write another shared module","write_paths":["src/shared.rs"]},
        {"role":"tester","task":"verify the build","write_paths":[]}
    ]"#;
    let runner = ScriptedRunner::new(
        plan,
        r#"{"verdict":"approve","notes":"plan is bounded and safe"}"#,
    );
    let config = SwarmConfig {
        max_parallel: 2,
        use_worktrees: false,
        ..test_config()
    };
    let engine = SwarmEngine::new(runner.clone(), config);
    let dir = tempfile::tempdir().expect("tempdir");
    let report = engine
        .run("change the shared module", dir.path())
        .await
        .expect("swarm run");
    assert_eq!(report.workers.len(), 3);
    assert!(!report.ok, "overlapping write paths must be reported");
    assert!(report.critic_notes.contains("bounded"));
    assert_eq!(
        runner.max_active.load(Ordering::SeqCst),
        1,
        "shared-workspace workers must be serialized"
    );

    let view = engine.hub().get(report.run_id).expect("run view");
    let kinds = view
        .events
        .iter()
        .map(|event| match &event.kind {
            SwarmEventKind::RunStarted { .. } => "started",
            SwarmEventKind::PlanProposed { .. } => "plan",
            SwarmEventKind::CriticReviewed { approved, .. } => {
                assert!(*approved);
                "critic"
            }
            SwarmEventKind::ConflictDetected { .. } => "conflict",
            SwarmEventKind::RunCompleted { .. } => "completed",
            _ => "other",
        })
        .collect::<Vec<_>>();
    assert_eq!(kinds.first(), Some(&"started"));
    assert!(kinds.contains(&"plan"));
    assert!(kinds.contains(&"critic"));
    assert!(kinds.contains(&"conflict"));
    assert_eq!(kinds.last(), Some(&"completed"));
}

#[tokio::test]
async fn critic_veto_stops_every_worker() {
    let plan = r#"[{"role":"coder","task":"edit files","write_paths":["src/lib.rs"]}]"#;
    let runner = ScriptedRunner::new(plan, r#"{"verdict":"revise","notes":"missing tests"}"#);
    let engine = SwarmEngine::new(
        runner,
        SwarmConfig {
            use_worktrees: false,
            ..test_config()
        },
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let error = engine.run("do work", dir.path()).await.expect_err("veto");
    assert!(matches!(error, SwarmError::Rejected(_)));
    let runs = engine.hub().list();
    assert_eq!(runs.len(), 1);
    let view = engine.hub().get(runs[0].id).expect("view");
    assert!(!view.events.iter().any(|event| {
        matches!(
            event.kind,
            SwarmEventKind::AgentSpawned {
                role: AgentRole::Coder,
                ..
            }
        )
    }));
}

#[tokio::test]
async fn malformed_plans_fail_closed() {
    let runner = ScriptedRunner::new("not json", r#"{"verdict":"approve","notes":"ok"}"#);
    let engine = SwarmEngine::new(
        runner,
        SwarmConfig {
            use_worktrees: false,
            ..test_config()
        },
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let error = engine.run("goal", dir.path()).await.expect_err("bad plan");
    assert!(matches!(error, SwarmError::InvalidPlan(_)));
}

struct FallbackRunner;

#[async_trait]
impl SwarmSessionRunner for FallbackRunner {
    async fn run_agent(&self, request: SwarmAgentRequest) -> Result<SwarmAgentReply, SwarmError> {
        match request.role {
            AgentRole::Planner => Ok(SwarmAgentReply {
                text: r#"[{"role":"coder","task":"write notes","write_paths":["notes.md"]}]"#
                    .to_string(),
                session_id: None,
                touched_files: Vec::new(),
                tool_count: 0,
            }),
            AgentRole::Critic if request.model.starts_with("mock-gamma/") => Err(
                SwarmError::Agent("provider mock-gamma returned HTTP 503".to_string()),
            ),
            AgentRole::Critic => Ok(SwarmAgentReply {
                text: r#"{"verdict":"approve","notes":"fallback critic approved"}"#.to_string(),
                session_id: None,
                touched_files: Vec::new(),
                tool_count: 0,
            }),
            _ => Ok(SwarmAgentReply {
                text: "worker done".to_string(),
                session_id: None,
                touched_files: vec!["notes.md".to_string()],
                tool_count: 1,
            }),
        }
    }
}

#[tokio::test]
async fn critic_failure_uses_an_explicit_surfaced_fallback() {
    let config = SwarmConfig {
        plan_model: "mock-beta/model-planner".to_string(),
        critic_model: "mock-gamma/model-critic".to_string(),
        critic_fallback: Some("mock-alpha/model-fast".to_string()),
        worker_model: "mock-alpha/model-coder".to_string(),
        use_worktrees: false,
        ..test_config()
    };
    let engine = SwarmEngine::new(Arc::new(FallbackRunner), config);
    let dir = tempfile::tempdir().expect("tempdir");
    let report = engine
        .run("write notes", dir.path())
        .await
        .expect("fallback");
    assert!(report.ok);
    assert!(report.critic_notes.contains("fallback critic"));
    let view = engine.hub().get(report.run_id).expect("view");
    assert!(view.events.iter().any(|event| matches!(
        &event.kind,
        SwarmEventKind::RouteChanged { from, to, .. }
            if from.starts_with("mock-gamma/") && to.starts_with("mock-alpha/")
    )));
}

struct CapturingWorktrees {
    names: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl fcode_swarm::WorktreeProvider for CapturingWorktrees {
    fn create(&self, name: &str) -> Result<Option<fcode_swarm::WorktreeLease>, SwarmError> {
        self.names.lock().expect("names").push(name.to_string());
        Ok(None)
    }
}

#[tokio::test]
async fn worktree_leases_are_unique_across_consecutive_runs() {
    let names = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runner = Arc::new(FallbackRunner);
    let config = SwarmConfig {
        plan_model: "mock-beta/model-planner".to_string(),
        critic_model: "mock-alpha/model-fast".to_string(),
        critic_fallback: None,
        worker_model: "mock-alpha/model-coder".to_string(),
        use_worktrees: true,
        ..test_config()
    };
    let engine = SwarmEngine::new(runner, config).with_worktrees(Arc::new(CapturingWorktrees {
        names: std::sync::Arc::clone(&names),
    }));
    let dir = tempfile::tempdir().expect("tempdir");
    engine.run("first", dir.path()).await.expect("first");
    engine.run("second", dir.path()).await.expect("second");
    let names = names.lock().expect("names").clone();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1], "worktree names must not collide");
}
