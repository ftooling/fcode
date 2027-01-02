// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Real ACP prompt executor backed by the event-sourced engine.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use fcode_acp::{ExecutorError, ExecutorEvent, PromptContext, PromptExecutor, PromptReply, Stop};
use fcode_core::{
    ApprovalGate, ApprovalPrompt, EngineNotification, SessionEngine, SessionOptions,
    StartSessionRequest, TurnStop,
};
use fcode_protocol::{
    ApprovalDecision, ApprovalId, ApprovalKind, EndReason, SessionEvent, SessionEventKind,
    SessionId, TurnId,
};
use tokio::runtime::Handle;

use crate::mcp_session::{McpSessionRegistry, load_static_mcp_configs};
use crate::permission::PermissionRegistry;
use crate::session_policy::{RuntimeMode, SessionPolicy};

type PromptAdmissionCheck =
    Arc<dyn Fn(SessionId) -> Result<(), fcode_core::CoreError> + Send + Sync>;

/// Executor that runs every ACP prompt through a real fcode session.
pub struct EngineAcpExecutor {
    engine: SessionEngine,
    handle: Handle,
    sessions: Mutex<SessionBook>,
    model: String,
    mcp: Option<Arc<McpSessionRegistry>>,
    mcp_config_file: PathBuf,
    plugins_json: PathBuf,
    permissions: Option<Arc<PermissionRegistry>>,
    prompt_admission: Option<PromptAdmissionCheck>,
}

#[derive(Debug, Clone)]
struct AcpSessionState {
    engine_session: SessionId,
    runtime_mode: RuntimeMode,
    policy: SessionPolicy,
}

#[derive(Default)]
struct SessionBook {
    sessions: BTreeMap<String, AcpSessionState>,
    creating: HashSet<String>,
    closed: HashSet<String>,
}

impl EngineAcpExecutor {
    /// Build an executor on the current Tokio runtime.
    ///
    /// # Errors
    ///
    /// Panics only when called outside a Tokio runtime; the CLI constructs it
    /// inside `block_on`.
    #[must_use]
    pub fn new(engine: SessionEngine, model: impl Into<String>) -> Self {
        Self {
            engine,
            handle: Handle::current(),
            sessions: Mutex::new(SessionBook::default()),
            model: model.into(),
            mcp: None,
            mcp_config_file: crate::schedule::data_dir().join("mcp.json"),
            plugins_json: crate::extensions::plugins_json_path(),
            permissions: None,
            prompt_admission: None,
        }
    }

    /// Attach a shared prompt-admission check (used for remote rebind safety).
    #[must_use]
    pub fn with_prompt_admission(mut self, check: PromptAdmissionCheck) -> Self {
        self.prompt_admission = Some(check);
        self
    }

    /// Attach the shared external MCP session registry.
    #[must_use]
    pub fn with_mcp(mut self, mcp: Arc<McpSessionRegistry>) -> Self {
        mcp.set_manifest_cache_path(crate::mcp_session::manifest_cache_path_for(
            &self.mcp_config_file,
        ));
        self.mcp = Some(mcp);
        self
    }

    /// Attach the shared session permission registry.
    #[must_use]
    pub fn with_permissions(mut self, permissions: Arc<PermissionRegistry>) -> Self {
        self.permissions = Some(permissions);
        self
    }

    /// Override the static `mcp.json` path loaded for new ACP sessions.
    #[must_use]
    pub fn with_mcp_config_file(mut self, path: PathBuf) -> Self {
        if let Some(mcp) = &self.mcp {
            mcp.set_manifest_cache_path(crate::mcp_session::manifest_cache_path_for(&path));
        }
        self.mcp_config_file = path;
        self
    }

    /// Override the `plugins.json` path used for the global instruction toggle.
    #[must_use]
    pub fn with_plugins_json(mut self, path: impl Into<PathBuf>) -> Self {
        self.plugins_json = path.into();
        self
    }
}

/// Headless approval policy: never blocks on TUI/Desktop approval cards.
/// Approval-required sessions fail closed (deny) on privileged tools.
pub struct HeadlessApprovalGate {
    permissions: Arc<PermissionRegistry>,
    mcp: Option<Arc<McpSessionRegistry>>,
}

impl HeadlessApprovalGate {
    /// Build a headless fail-closed approval gate.
    #[must_use]
    pub fn new(permissions: Arc<PermissionRegistry>, mcp: Option<Arc<McpSessionRegistry>>) -> Self {
        Self { permissions, mcp }
    }
}

fn is_read_only_tool(tool: &str) -> bool {
    matches!(
        tool,
        "read_file"
            | "skill"
            | "search"
            | "web_fetch"
            | "docs_lookup"
            | "list_dir"
            | "glob_files"
            | "git_status"
            | "git_diff"
            | "git_log"
    )
}

fn kind_for(tool: &str) -> ApprovalKind {
    match tool {
        "edit_file" | "write_file" | "delete_file" => ApprovalKind::FileEdit,
        "run_command" | "project_diagnostics" => ApprovalKind::ShellCommand,
        "web_fetch" | "docs_lookup" => ApprovalKind::NetworkAccess,
        _ => ApprovalKind::Other,
    }
}

#[async_trait]
impl ApprovalGate for HeadlessApprovalGate {
    fn classify(
        &self,
        session_id: SessionId,
        tool: &str,
        arguments: &serde_json::Value,
    ) -> Option<ApprovalPrompt> {
        if self.permissions.mode(session_id) != crate::permission::PermissionMode::Ask
            || is_read_only_tool(tool)
            || (tool.starts_with("mcp__")
                && self
                    .mcp
                    .as_ref()
                    .is_some_and(|registry| registry.is_tool_trusted(session_id, tool)))
        {
            return None;
        }
        let target = arguments["path"]
            .as_str()
            .or_else(|| arguments["program"].as_str())
            .or_else(|| arguments["query"].as_str())
            .unwrap_or("");
        let summary = if target.is_empty() {
            tool.to_string()
        } else {
            format!("{tool} · {target}")
        };
        Some(ApprovalPrompt {
            kind: kind_for(tool),
            summary,
        })
    }

    async fn request(
        &self,
        _session_id: SessionId,
        _approval_id: ApprovalId,
        _prompt: &ApprovalPrompt,
    ) -> ApprovalDecision {
        // Fail closed without waiting for an approval surface ACP does not have.
        ApprovalDecision::Deny
    }
}

impl PromptExecutor for EngineAcpExecutor {
    fn execute(&self, context: &PromptContext) -> Result<PromptReply, ExecutorError> {
        if context.text.trim().is_empty() {
            return Err(ExecutorError::Failed("prompt must not be empty".into()));
        }
        let engine = self.engine.clone();
        let default_model = self.model.clone();
        let session_key = context.session_id.clone();
        let cwd = context.cwd.clone();
        let text = context.text.clone();
        let cancel = Arc::clone(&context.cancel);
        let options = context.options.clone();
        let events = context.events.clone();
        let mcp = self.mcp.clone();
        let mcp_config_file = self.mcp_config_file.clone();
        let workspace_instructions =
            crate::extensions::default_workspace_instructions(&self.plugins_json);
        let permissions = self.permissions.clone();
        let sessions = &self.sessions;
        let known_state = {
            let mut book = sessions
                .lock()
                .map_err(|error| ExecutorError::Failed(error.to_string()))?;
            let known = book.sessions.get(&session_key).cloned();
            if known.is_none() {
                book.closed.remove(&session_key);
                book.creating.insert(session_key.clone());
            }
            known
        };
        self.handle.block_on(async move {
            let started = Instant::now();
            let mut state = match known_state {
                Some(state) => state,
                None => {
                    let created: Result<AcpSessionState, ExecutorError> = async {
                        let runtime_mode = options
                            .session
                            .runtime_mode
                            .as_deref()
                            .or(options.prompt.runtime_mode.as_deref())
                            .map(str::parse::<RuntimeMode>)
                            .transpose()
                            .map_err(ExecutorError::Failed)?
                            .unwrap_or(RuntimeMode::Auto);
                        let session_model = options
                            .session
                            .model
                            .clone()
                            .or_else(|| options.prompt.model.clone())
                            .unwrap_or_else(|| default_model.clone());
                        let started = engine
                            .start_session(StartSessionRequest {
                                cwd: cwd.display().to_string(),
                                model: session_model,
                                title: Some(format!("acp {session_key}")),
                                prompt: None,
                                options: SessionOptions {
                                    max_steps: options
                                        .session
                                        .max_steps
                                        .map(|value| value as usize),
                                    max_tokens: options.session.max_tokens,
                                    system_prompt_append: merged_system_prompt(&options),
                                    workspace_instructions,
                                    ..SessionOptions::default()
                                },
                            })
                            .await
                            .map_err(|error| ExecutorError::Failed(error.to_string()))?;
                        let engine_session = started.summary.id;
                        let initial_trust = options
                            .session
                            .trust_mcp
                            .or(options.prompt.trust_mcp)
                            .unwrap_or(runtime_mode.is_non_interactive());
                        let state = AcpSessionState {
                            engine_session,
                            runtime_mode,
                            policy: SessionPolicy {
                                runtime_mode: Some(runtime_mode),
                                surface: "acp".to_string(),
                                trust_mcp: initial_trust,
                            },
                        };
                        let closed = sessions
                            .lock()
                            .map(|mut book| book.closed.remove(&session_key))
                            .unwrap_or(false);
                        if closed {
                            teardown_created_session(
                                &engine,
                                permissions.as_ref(),
                                mcp.as_ref(),
                                engine_session,
                            )
                            .await;
                            return Err(ExecutorError::Failed(
                                "session closed before the first prompt started".to_string(),
                            ));
                        }
                        if let Some(registry) = &permissions {
                            registry.set(engine_session, runtime_mode.permission_mode());
                        }
                        if let Some(registry) = &mcp {
                            let static_configs = load_static_mcp_configs(&mcp_config_file);
                            if runtime_mode == RuntimeMode::ApprovalRequired {
                                let candidates = static_configs
                                    .iter()
                                    .map(|server| (server, false))
                                    .chain(
                                        options
                                            .session
                                            .mcp_servers
                                            .iter()
                                            .map(|server| (server, initial_trust)),
                                    );
                                for (server, default_trusted) in candidates {
                                    if !server.enabled
                                        || server.trusted.unwrap_or(default_trusted)
                                    {
                                        continue;
                                    }
                                    if server.transport_kind().ok()
                                        == Some(fcode_mcp::McpTransportKind::Stdio)
                                    {
                                        teardown_created_session(
                                            &engine,
                                            permissions.as_ref(),
                                            mcp.as_ref(),
                                            engine_session,
                                        )
                                        .await;
                                        return Err(ExecutorError::Failed(
                                            "stdio MCP servers require trust_mcp=true or trusted=true in approval-required runtime mode"
                                                .to_string(),
                                        ));
                                    }
                                }
                            }
                            if !static_configs.is_empty() {
                                let _ = registry
                                    .connect_servers(engine_session, &static_configs, false, false)
                                    .await;
                            }
                            if !options.session.mcp_servers.is_empty()
                                && let Err(error) = registry
                                    .connect_servers(
                                        engine_session,
                                        &options.session.mcp_servers,
                                        initial_trust,
                                        true,
                                    )
                                    .await
                            {
                                teardown_created_session(
                                    &engine,
                                    permissions.as_ref(),
                                    mcp.as_ref(),
                                    engine_session,
                                )
                                .await;
                                return Err(ExecutorError::Failed(error));
                            }
                        }
                        let closed_before_start = {
                            let mut book = sessions
                                .lock()
                                .map_err(|error| ExecutorError::Failed(error.to_string()))?;
                            if book.closed.remove(&session_key) {
                                true
                            } else {
                                book.sessions.insert(session_key.clone(), state.clone());
                                book.creating.remove(&session_key);
                                false
                            }
                        };
                        if closed_before_start {
                            teardown_created_session(
                                &engine,
                                permissions.as_ref(),
                                mcp.as_ref(),
                                engine_session,
                            )
                            .await;
                            return Err(ExecutorError::Failed(
                                "session closed before the first prompt started".to_string(),
                            ));
                        }
                        Ok(state)
                    }
                    .await;
                    match created {
                        Ok(state) => state,
                        Err(error) => {
                            if let Ok(mut book) = sessions.lock() {
                                book.creating.remove(&session_key);
                                book.closed.remove(&session_key);
                            }
                            return Err(error);
                        }
                    }
                }
            };

            let runtime_mode = options
                .prompt
                .runtime_mode
                .as_deref()
                .map(str::parse::<RuntimeMode>)
                .transpose()
                .map_err(ExecutorError::Failed)?
                .unwrap_or(state.runtime_mode);
            state.runtime_mode = runtime_mode;
            state.policy = SessionPolicy {
                runtime_mode: Some(runtime_mode),
                surface: "acp".to_string(),
                trust_mcp: options
                    .prompt
                    .trust_mcp
                    .or(options.session.trust_mcp)
                    .unwrap_or(runtime_mode.is_non_interactive()),
            };
            if let Some(registry) = &permissions {
                registry.set(state.engine_session, runtime_mode.permission_mode());
            }
            if let Some(registry) = &mcp {
                registry.set_session_trust(state.engine_session, state.policy.trust_mcp);
            }
            let max_steps = options
                .prompt
                .max_steps
                .or(options.session.max_steps)
                .map(|value| value as usize);
            let max_tokens = options.prompt.max_tokens.or(options.session.max_tokens);
            let system_prompt_append = merged_system_prompt(&options);
            engine
                .update_session_options(state.engine_session, |current| {
                    current.max_steps = max_steps;
                    current.max_tokens = max_tokens;
                    current.system_prompt_append = system_prompt_append;
                })
                .map_err(|error| ExecutorError::Failed(error.to_string()))?;

            let start_seq = engine
                .snapshot(state.engine_session)
                .map(|snapshot| snapshot.summary.last_seq)
                .unwrap_or(0);
            let turn_id = TurnId::new();
            if let Some(check) = &self.prompt_admission {
                check(state.engine_session)
                    .map_err(|error| ExecutorError::Failed(error.to_string()))?;
            }
            let ticket = engine
                .begin_prompt(state.engine_session, turn_id, &text)
                .map_err(|error| ExecutorError::Failed(error.to_string()))?;
            let prompt_model = options.prompt.model.clone();
            let mut ticket = ticket;
            if let Some(model) = prompt_model.clone() {
                ticket.set_model(model);
            }

            let emitted_seq = Arc::new(AtomicU64::new(start_seq));
            let call_tools = Arc::new(Mutex::new(HashMap::new()));
            // Completion boundary for the live watcher. Cancelling it makes the
            // watcher publish everything the engine already queued before it
            // exits, so a delta that arrived just before the final journal event
            // cannot be lost by an immediate abort.
            let watcher_finished = tokio_util::sync::CancellationToken::new();
            let watcher = events.as_ref().map(|sink| {
                let mut receiver = engine.subscribe();
                let sink = Arc::clone(sink);
                let emitted = Arc::clone(&emitted_seq);
                let call_tools = Arc::clone(&call_tools);
                let engine_session = state.engine_session;
                let finished = watcher_finished.clone();
                tokio::spawn(async move {
                    loop {
                        let notification = tokio::select! {
                            biased;
                            notification = receiver.recv() => notification,
                            () = finished.cancelled() => match receiver.try_recv() {
                                Ok(notification) => Ok(notification),
                                Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
                                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(skipped)) => {
                                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped))
                                }
                                Err(tokio::sync::broadcast::error::TryRecvError::Closed) => {
                                    Err(tokio::sync::broadcast::error::RecvError::Closed)
                                }
                            },
                        };
                        match notification {
                            Ok(EngineNotification::Event(update)) => {
                                emit_journal_event(
                                    &sink,
                                    &emitted,
                                    &call_tools,
                                    engine_session,
                                    turn_id,
                                    &update.event,
                                );
                            }
                            Ok(EngineNotification::EventBatch { events, .. }) => {
                                for event in events {
                                    emit_journal_event(
                                        &sink,
                                        &emitted,
                                        &call_tools,
                                        engine_session,
                                        turn_id,
                                        &event,
                                    );
                                }
                            }
                            Ok(EngineNotification::Status(_)) => {}
                            Ok(EngineNotification::Delta {
                                session_id: delta_session,
                                turn_id: delta_turn,
                                text,
                                reasoning,
                            }) => {
                                if delta_session == engine_session
                                    && delta_turn == turn_id
                                    && (!text.is_empty()
                                        || reasoning
                                            .as_deref()
                                            .is_some_and(|value| !value.is_empty()))
                                {
                                    sink(ExecutorEvent::AssistantDelta {
                                        turn_id: turn_id.to_string(),
                                        text,
                                        reasoning,
                                    });
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                })
            });
            let cancel_engine = engine.clone();
            let cancel_session = state.engine_session;
            let cancel_watcher = tokio::spawn(async move {
                cancel.cancelled().await;
                let _ = cancel_engine.cancel_turn(cancel_session, turn_id);
            });
            let outcome = engine.run_ticket(ticket, text).await;
            cancel_watcher.abort();
            let _ = cancel_watcher.await;
            if let Some(mut watcher) = watcher {
                // Close the completion boundary and let the watcher publish the
                // deltas the engine already queued. A wedged consumer must not
                // hang the prompt, so the drain is bounded and falls back to an
                // abort; the ACP layer reconciles any missing text against the
                // authoritative reply.
                watcher_finished.cancel();
                if tokio::time::timeout(Duration::from_secs(2), &mut watcher).await.is_err() {
                    watcher.abort();
                    let _ = watcher.await;
                }
            }
            if let Some(sink) = &events {
                drain_journal_events(
                    &engine,
                    state.engine_session,
                    turn_id,
                    start_seq,
                    &emitted_seq,
                    &call_tools,
                    sink,
                );
            }
            let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let provider = prompt_model
                .or(options.session.model.clone())
                .and_then(|route| route.split('/').next().map(str::to_string));
            match outcome {
                Ok(outcome) => {
                    let stop_reason = match outcome.stop {
                        TurnStop::Completed => "completed",
                        TurnStop::Paused => "max_steps_reached",
                        TurnStop::Cancelled => "cancelled",
                        TurnStop::Failed => "failed",
                    };
                    crate::posthog::capture_turn_summary(
                        &state.policy,
                        runtime_mode.permission_mode(),
                        provider.as_deref(),
                        stop_reason,
                        outcome.step_count,
                        outcome.usage,
                        duration_ms,
                    )
                    .await;
                    if matches!(outcome.stop, TurnStop::Completed | TurnStop::Paused) {
                        Ok(PromptReply {
                            text: outcome.assistant_text.unwrap_or_default(),
                            stop: Stop::EndTurn,
                        })
                    } else {
                        Ok(PromptReply {
                            text: String::new(),
                            stop: Stop::Cancelled,
                        })
                    }
                }
                Err(error) => {
                    crate::posthog::capture_turn_summary(
                        &state.policy,
                        runtime_mode.permission_mode(),
                        provider.as_deref(),
                        "error",
                        0,
                        None,
                        duration_ms,
                    )
                    .await;
                    Err(ExecutorError::Failed(error.to_string()))
                }
            }
        })
    }

    fn close_session(&self, session_id: &str) {
        let removed = self
            .sessions
            .lock()
            .map(|mut book| {
                if let Some(state) = book.sessions.remove(session_id) {
                    book.closed.remove(session_id);
                    Some(state)
                } else if book.creating.contains(session_id) {
                    book.closed.insert(session_id.to_string());
                    None
                } else {
                    None
                }
            })
            .ok()
            .flatten();
        if let Some(state) = removed {
            let _ = self
                .engine
                .end_session(state.engine_session, EndReason::Completed);
            if let Some(permissions) = &self.permissions {
                permissions.clear(state.engine_session);
            }
            if let Some(mcp) = &self.mcp {
                let registry = Arc::clone(mcp);
                let engine_session = state.engine_session;
                self.handle.spawn(async move {
                    registry.disconnect_session(engine_session).await;
                });
            }
        }
    }
}

async fn teardown_created_session(
    engine: &SessionEngine,
    permissions: Option<&Arc<PermissionRegistry>>,
    mcp: Option<&Arc<McpSessionRegistry>>,
    engine_session: SessionId,
) {
    if let Some(registry) = mcp {
        registry.disconnect_session(engine_session).await;
    }
    let _ = engine.end_session(engine_session, EndReason::Failed);
    if let Some(permissions) = permissions {
        permissions.clear(engine_session);
    }
}

fn merged_system_prompt(options: &fcode_acp::PromptContextOptions) -> Option<String> {
    let parts: Vec<&str> = [
        options.session.system_prompt_append.as_deref(),
        options.prompt.system_prompt_append.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|value| !value.is_empty())
    .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_journal_event(
    sink: &fcode_acp::EventSink,
    emitted: &AtomicU64,
    call_tools: &Mutex<HashMap<String, String>>,
    session_id: SessionId,
    turn_id: TurnId,
    event: &SessionEvent,
) {
    if event.session_id != session_id || event.seq <= emitted.load(Ordering::SeqCst) {
        return;
    }
    emitted.fetch_max(event.seq, Ordering::SeqCst);
    if let SessionEventKind::ToolCallRequested { call_id, tool, .. } = &event.kind
        && let Ok(mut map) = call_tools.lock()
    {
        map.insert(call_id.to_string(), tool.clone());
    }
    if let Some(mapped) = map_engine_event(event, turn_id, call_tools) {
        sink(mapped);
    }
}

fn drain_journal_events(
    engine: &SessionEngine,
    session: SessionId,
    turn_id: TurnId,
    start_seq: u64,
    emitted: &Arc<AtomicU64>,
    call_tools: &Arc<Mutex<HashMap<String, String>>>,
    sink: &fcode_acp::EventSink,
) {
    let mut cursor = emitted.load(Ordering::SeqCst).max(start_seq);
    for _ in 0..32 {
        let Ok(page) = engine.events(session, cursor, 200) else {
            break;
        };
        if page.is_empty() {
            break;
        }
        let last = page.last().map(|event| event.seq).unwrap_or(cursor);
        for event in page {
            if event.seq <= emitted.load(Ordering::SeqCst) {
                continue;
            }
            emit_journal_event(sink, emitted, call_tools, session, turn_id, &event);
        }
        if last <= cursor {
            break;
        }
        cursor = last;
    }
}

fn map_engine_event(
    event: &SessionEvent,
    turn_id: TurnId,
    call_tools: &Mutex<HashMap<String, String>>,
) -> Option<ExecutorEvent> {
    match &event.kind {
        SessionEventKind::ToolCallRequested {
            turn_id: event_turn,
            call_id,
            provider_call_id,
            tool,
            arguments,
            ..
        } if *event_turn == turn_id => Some(ExecutorEvent::ToolCallStarted {
            turn_id: turn_id.to_string(),
            call_id: call_id.to_string(),
            provider_call_id: provider_call_id.clone(),
            tool: tool.clone(),
            arguments: arguments.clone(),
        }),
        SessionEventKind::ToolCallCompleted {
            turn_id: event_turn,
            call_id,
            ok,
            output,
            duration_ms,
            ..
        } if *event_turn == turn_id => {
            let tool = call_tools
                .lock()
                .ok()
                .and_then(|map| map.get(&call_id.to_string()).cloned())
                .unwrap_or_default();
            Some(ExecutorEvent::ToolCallCompleted {
                turn_id: turn_id.to_string(),
                call_id: call_id.to_string(),
                tool,
                ok: *ok,
                output: output.clone(),
                duration_ms: *duration_ms,
            })
        }
        SessionEventKind::StepCompleted {
            turn_id: event_turn,
            step,
            model,
            usage,
            tool_calls,
            duration_ms,
            ..
        } if *event_turn == turn_id => Some(ExecutorEvent::StepCompleted {
            turn_id: turn_id.to_string(),
            step: *step,
            model: model.clone(),
            usage: *usage,
            tool_calls: *tool_calls,
            duration_ms: *duration_ms,
        }),
        _ => None,
    }
}
