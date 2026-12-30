// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! ACP v1 agent connection.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    AgentCapabilities, AuthMethod, AuthMethodTerminal, CancelNotification, CloseSessionRequest,
    CloseSessionResponse, ContentBlock, ContentChunk, InitializeRequest, InitializeResponse,
    McpCapabilities, McpServer, MessageId, NewSessionRequest, NewSessionResponse, PromptRequest,
    PromptResponse, SessionCapabilities, SessionNotification, SessionSystemPromptCapabilities,
    SessionUpdate, StopReason, SystemPrompt, SystemPromptMode, TextContent, ToolCall, ToolCallId,
    ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, UsageUpdate,
};
use agent_client_protocol::v1::{ConnectionTo, Responder};
use agent_client_protocol::{
    Agent, Client, ConnectTo, Error, Result, on_receive_notification, on_receive_request,
};
use fcode_mcp::McpServerConfig;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::executor::{
    CancelToken, ExecutorEvent, PromptContext, PromptExecutor, PromptReply, Stop,
};
use crate::options::{
    PromptContextOptions, SessionConfig, apply_session_meta, parse_prompt_meta,
    parse_system_prompt_blocks,
};
use crate::sessions::{
    PromptStart, SessionRegistry, busy_error, canonical_workspace, session_error,
};

/// Serve one ACP v1 connection over `transport`.
pub async fn serve_with_transport<T>(transport: T, executor: Arc<dyn PromptExecutor>) -> Result<()>
where
    T: ConnectTo<Agent> + Send + 'static,
{
    let sessions = Arc::new(SessionRegistry::default());
    let terminal_auth = Arc::new(AtomicBool::new(false));
    Agent
        .v1()
        .name("fcode-acp-v1")
        .on_receive_request(
            {
                let terminal_auth = Arc::clone(&terminal_auth);
                async move |request: InitializeRequest,
                            responder: Responder<InitializeResponse>,
                            _connection: ConnectionTo<Client>| {
                    if request.protocol_version != ProtocolVersion::V1 {
                        return responder.respond_with_error(Error::invalid_params().data(
                            format!(
                                "this endpoint supports ACP v1 only, got {}",
                                request.protocol_version.as_u16()
                            ),
                        ));
                    }
                    let terminal_enabled = request.client_capabilities.auth.terminal;
                    terminal_auth.store(terminal_enabled, Ordering::SeqCst);
                    let capabilities = AgentCapabilities::new()
                        .mcp_capabilities(McpCapabilities::new().http(true).sse(true))
                        .session_capabilities(
                            SessionCapabilities::new()
                                .system_prompt(SessionSystemPromptCapabilities::new()),
                        );
                    responder.respond(
                        InitializeResponse::new(ProtocolVersion::V1)
                            .agent_capabilities(capabilities)
                            .agent_info(agent_client_protocol::v1::schema::Implementation::new(
                                "fcode",
                                fcode_protocol::PROTOCOL_VERSION,
                            ))
                            .auth_methods(advertised_auth_methods(terminal_enabled)),
                    )
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let sessions = Arc::clone(&sessions);
                async move |request: NewSessionRequest,
                            responder: Responder<NewSessionResponse>,
                            _connection: ConnectionTo<Client>| {
                    let cwd = match canonical_workspace(request.cwd) {
                        Ok(cwd) => cwd,
                        Err(error) => return responder.respond_with_error(error),
                    };
                    let mut config = SessionConfig::default();
                    match convert_mcp_servers(request.mcp_servers) {
                        Ok(servers) => config.mcp_servers = servers,
                        Err(error) => return responder.respond_with_error(error),
                    }
                    match system_prompt_append(request.system_prompt.as_ref()) {
                        Ok(Some(append)) => config.system_prompt_append = Some(append),
                        Ok(None) => {}
                        Err(error) => return responder.respond_with_error(error),
                    }
                    if let Err(message) = apply_session_meta(&mut config, request.meta.as_ref()) {
                        return responder.respond_with_error(Error::invalid_params().data(message));
                    }
                    let session_id = sessions.create_with_config(cwd, config);
                    responder.respond(NewSessionResponse::new(session_id))
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let sessions = Arc::clone(&sessions);
                let executor = Arc::clone(&executor);
                let terminal_auth = Arc::clone(&terminal_auth);
                async move |request: PromptRequest,
                            responder: Responder<PromptResponse>,
                            connection: ConnectionTo<Client>| {
                    let terminal_enabled = terminal_auth.load(Ordering::SeqCst);
                    let session_id = request.session_id.to_string();
                    let (cwd, cancel, config) = match sessions.begin_prompt(&session_id) {
                        PromptStart::Ready {
                            cwd,
                            cancel,
                            config,
                        } => (cwd, cancel, config),
                        PromptStart::Busy => return responder.respond_with_error(busy_error()),
                        PromptStart::NotFound => {
                            return responder.respond_with_error(Error::from(session_error(
                                request.session_id.clone(),
                            )));
                        }
                    };
                    let text = match prompt_text(&request.prompt) {
                        Ok(text) => text,
                        Err(error) => {
                            sessions.finish_prompt(&session_id, &cancel);
                            return responder.respond_with_error(error);
                        }
                    };
                    let prompt_options = match parse_prompt_meta(request.meta.as_ref()) {
                        Ok(options) => options,
                        Err(message) => {
                            sessions.finish_prompt(&session_id, &cancel);
                            return responder
                                .respond_with_error(Error::invalid_params().data(message));
                        }
                    };
                    let context = PromptContext {
                        session_id: session_id.clone(),
                        cwd,
                        text,
                        cancel: Arc::clone(&cancel),
                        options: PromptContextOptions {
                            session: config,
                            prompt: prompt_options,
                        },
                        events: None,
                    };
                    // The turn runs in a background task so the connection loop can
                    // receive `session/cancel` while the executor is busy.
                    let turn_executor = Arc::clone(&executor);
                    let turn_sessions = Arc::clone(&sessions);
                    tokio::spawn(async move {
                        if let Err(error) = execute_turn(
                            turn_executor,
                            turn_sessions,
                            request,
                            responder,
                            connection,
                            context,
                            cancel,
                            terminal_enabled,
                        )
                        .await
                        {
                            eprintln!("fcode-acp v1: prompt task ended with {error}");
                        }
                    });
                    Ok(())
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let sessions = Arc::clone(&sessions);
                let executor = Arc::clone(&executor);
                async move |request: CloseSessionRequest,
                            responder: Responder<CloseSessionResponse>,
                            _connection: ConnectionTo<Client>| {
                    let raw = request.session_id.to_string();
                    sessions.close(&request.session_id);
                    executor.close_session(&raw);
                    responder.respond(CloseSessionResponse::new())
                }
            },
            on_receive_request!(),
        )
        .on_receive_notification(
            {
                let sessions = Arc::clone(&sessions);
                async move |notification: CancelNotification, _connection: ConnectionTo<Client>| {
                    sessions.cancel(&notification.session_id.to_string());
                    Ok(())
                }
            },
            on_receive_notification!(),
        )
        .connect_to(transport)
        .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_turn(
    executor: Arc<dyn PromptExecutor>,
    sessions: Arc<SessionRegistry>,
    request: PromptRequest,
    responder: Responder<PromptResponse>,
    connection: ConnectionTo<Client>,
    mut context: PromptContext,
    cancel: Arc<CancelToken>,
    terminal_enabled: bool,
) -> Result<()> {
    let session_id = request.session_id.to_string();
    let (event_tx, mut event_rx) = tokio::sync::mpsc::unbounded_channel::<ExecutorEvent>();
    context.events = Some(Arc::new(move |event| {
        let _ = event_tx.send(event);
    }));
    let mut task = tokio::task::spawn_blocking(move || executor.execute(&context));
    enum Exit {
        Reply(std::result::Result<PromptReply, crate::executor::ExecutorError>),
        Cancelled,
        SendError(Error),
    }
    let mut streamed = crate::executor::StreamReplay::default();
    let exit = loop {
        tokio::select! {
            biased;
            result = &mut task => {
                break Exit::Reply(match result {
                    Ok(reply) => reply,
                    Err(error) => Err(crate::executor::ExecutorError::Failed(format!(
                        "executor task failed: {error}"
                    ))),
                });
            }
            Some(event) = event_rx.recv() => {
                match &event {
                    ExecutorEvent::AssistantDelta { turn_id, text, .. } => {
                        streamed.record(turn_id, text);
                    }
                    ExecutorEvent::ToolCallStarted { .. } | ExecutorEvent::StepCompleted { .. } => {
                        streamed.break_message()
                    }
                    _ => {}
                }
                if let Err(error) = send_v1_event(&connection, &request.session_id, &streamed, event) {
                    cancel.cancel();
                    break Exit::SendError(error);
                }
            }
            () = cancel.cancelled() => {
                break Exit::Cancelled;
            }
        }
    };
    let reply =
        match exit {
            Exit::Cancelled => {
                // Answer the client promptly, but keep the foreground slot
                // until the cooperative executor has actually exited. Then
                // flush what it streamed before releasing the slot: the
                // engine journals this partial text, so delivering it keeps
                // the client from reloading to text it was never shown.
                let result = responder.respond(PromptResponse::new(StopReason::Cancelled));
                let _ = task.await;
                while let Ok(event) = event_rx.try_recv() {
                    match &event {
                        ExecutorEvent::AssistantDelta { turn_id, text, .. } => {
                            streamed.record(turn_id, text);
                        }
                        ExecutorEvent::ToolCallStarted { .. }
                        | ExecutorEvent::StepCompleted { .. } => streamed.break_message(),
                        _ => {}
                    }
                    let _ = send_v1_event(&connection, &request.session_id, &streamed, event);
                }
                sessions.finish_prompt(&session_id, &cancel);
                return result;
            }
            Exit::SendError(error) => {
                // A failed client notification must not leave a detached executor
                // running after the paper slot is released.
                let _ = task.await;
                let result = responder.respond_with_error(error);
                sessions.finish_prompt(&session_id, &cancel);
                return result;
            }
            Exit::Reply(Ok(reply)) => reply,
            Exit::Reply(Err(error)) => {
                // A fast executor can enqueue deltas and fail before the biased
                // select reaches them. Deliver the retained partial text first:
                // the engine journals it, and a client that only sees the error
                // would reload to text it was never shown.
                while let Ok(event) = event_rx.try_recv() {
                    match &event {
                        ExecutorEvent::AssistantDelta { turn_id, text, .. } => {
                            streamed.record(turn_id, text);
                        }
                        ExecutorEvent::ToolCallStarted { .. }
                        | ExecutorEvent::StepCompleted { .. } => streamed.break_message(),
                        _ => {}
                    }
                    let _ = send_v1_event(&connection, &request.session_id, &streamed, event);
                }
                let protocol_error = match error {
                    crate::executor::ExecutorError::Unconfigured => {
                        auth_required_error(terminal_enabled)
                    }
                    other => Error::internal_error().data(other.to_string()),
                };
                let result = responder.respond_with_error(protocol_error);
                sessions.finish_prompt(&session_id, &cancel);
                return result;
            }
        };
    while let Ok(event) = event_rx.try_recv() {
        match &event {
            ExecutorEvent::AssistantDelta { turn_id, text, .. } => {
                streamed.record(turn_id, text);
            }
            ExecutorEvent::ToolCallStarted { .. } | ExecutorEvent::StepCompleted { .. } => {
                streamed.break_message()
            }
            _ => {}
        }
        if let Err(error) = send_v1_event(&connection, &request.session_id, &streamed, event) {
            let result = responder.respond_with_error(error);
            sessions.finish_prompt(&session_id, &cancel);
            return result;
        }
    }
    let cancelled = cancel.is_cancelled() || reply.stop == Stop::Cancelled;
    let stop_reason = if cancelled {
        StopReason::Cancelled
    } else {
        match reply.stop {
            Stop::EndTurn => StopReason::EndTurn,
            Stop::Refusal => StopReason::Refusal,
            Stop::Cancelled => StopReason::Cancelled,
        }
    };
    if !cancelled && !reply.text.is_empty() {
        // The durable reply is authoritative. Suppress it only when the stream
        // delivered exactly that text; a shorter stream must be completed,
        // otherwise the client loses the tail of the answer.
        let pending = match streamed.missing(&reply.text) {
            crate::executor::MissingReply::Complete => None,
            crate::executor::MissingReply::Tail { message_id, text } => Some((message_id, text)),
            crate::executor::MissingReply::Whole => {
                Some((Uuid::new_v4().to_string(), reply.text.as_str()))
            }
        };
        if let Some((message_id, text)) = pending {
            let message_id = MessageId::new(message_id);
            if let Err(error) = connection.send_notification(SessionNotification::new(
                request.session_id.clone(),
                SessionUpdate::AgentMessageChunk(
                    ContentChunk::new(ContentBlock::Text(TextContent::new(text)))
                        .message_id(message_id),
                ),
            )) {
                let result = responder.respond_with_error(error);
                sessions.finish_prompt(&session_id, &cancel);
                return result;
            }
        }
    }
    // Keep turn ownership through response delivery. The next prompt starts
    // only after this turn's client-visible state is complete.
    let result = responder.respond(PromptResponse::new(stop_reason));
    sessions.finish_prompt(&session_id, &cancel);
    result
}

fn terminal_auth_methods() -> Vec<AuthMethod> {
    vec![AuthMethod::Terminal(
        AuthMethodTerminal::new(crate::TERMINAL_AUTH_ID, crate::TERMINAL_AUTH_NAME)
            .description(crate::TERMINAL_AUTH_DESCRIPTION)
            .args(
                crate::TERMINAL_AUTH_ARGS
                    .iter()
                    .map(|arg| (*arg).to_string())
                    .collect(),
            ),
    )]
}

fn advertised_auth_methods(terminal_enabled: bool) -> Vec<AuthMethod> {
    if terminal_enabled {
        terminal_auth_methods()
    } else {
        Vec::new()
    }
}

fn auth_required_error(terminal_enabled: bool) -> Error {
    Error::auth_required().data(json!({
        "message": crate::AUTH_REQUIRED_MESSAGE,
        "authMethods": serde_json::to_value(advertised_auth_methods(terminal_enabled))
            .unwrap_or(Value::Null),
    }))
}

fn meta_map(value: Value) -> Option<Map<String, Value>> {
    value.as_object().cloned()
}

fn send_v1_event(
    connection: &ConnectionTo<Client>,
    session_id: &agent_client_protocol::v1::schema::SessionId,
    streamed: &crate::executor::StreamReplay,
    event: ExecutorEvent,
) -> Result<()> {
    let update = match event {
        ExecutorEvent::AssistantDelta { turn_id, text, .. } => SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::Text(TextContent::new(text)))
                .message_id(MessageId::new(streamed.message_id(&turn_id))),
        ),
        ExecutorEvent::ToolCallStarted {
            turn_id,
            call_id,
            provider_call_id,
            tool,
            arguments,
        } => {
            let meta = json!({
                "fcode_event": "tool_call_started",
                "turn_id": turn_id,
                "provider_call_id": provider_call_id,
            });
            SessionUpdate::ToolCall(
                ToolCall::new(ToolCallId::new(call_id), tool.clone())
                    .name(Some(tool))
                    .status(ToolCallStatus::InProgress)
                    .raw_input(Some(arguments))
                    .meta(meta_map(meta)),
            )
        }
        ExecutorEvent::ToolCallCompleted {
            turn_id,
            call_id,
            tool,
            ok,
            output,
            duration_ms,
        } => {
            let raw_output = json!({
                "ok": ok,
                "output": output,
                "duration_ms": duration_ms,
                "tool": tool,
            });
            let fields = ToolCallUpdateFields::new()
                .status(Some(if ok {
                    ToolCallStatus::Completed
                } else {
                    ToolCallStatus::Failed
                }))
                .raw_output(Some(raw_output));
            let meta = json!({
                "fcode_event": "tool_call_completed",
                "turn_id": turn_id,
                "tool": tool,
                "ok": ok,
                "duration_ms": duration_ms,
            });
            SessionUpdate::ToolCallUpdate(
                ToolCallUpdate::new(ToolCallId::new(call_id), fields).meta(meta_map(meta)),
            )
        }
        ExecutorEvent::StepCompleted {
            turn_id,
            step,
            model,
            usage,
            tool_calls,
            duration_ms,
        } => {
            let meta = json!({
                "fcode_event": "step_completed",
                "turn_id": turn_id,
                "step": step,
                "model": model,
                "tool_calls": tool_calls,
                "duration_ms": duration_ms,
                "input_tokens": usage.input_tokens,
                "output_tokens": usage.output_tokens,
                "reasoning_tokens": usage.reasoning_tokens,
                "cached_input_tokens": usage.cached_input_tokens,
            });
            SessionUpdate::UsageUpdate(UsageUpdate::new(usage.input_tokens, 0).meta(meta_map(meta)))
        }
    };
    connection.send_notification(SessionNotification::new(session_id.clone(), update))
}

fn convert_mcp_servers(servers: Vec<McpServer>) -> Result<Vec<McpServerConfig>> {
    let mut converted = Vec::new();
    for server in servers {
        let serialized = serde_json::to_value(&server).ok();
        let meta = serialized.as_ref().and_then(|value| {
            value
                .get("_meta")
                .or_else(|| value.get("meta"))
                .filter(|value| value.is_object())
        });
        let pick = |key: &str| meta.and_then(|value| value.get(key));
        let timeout_ms = pick("timeout_ms")
            .or_else(|| pick("timeoutMs"))
            .and_then(Value::as_u64);
        let bearer_token = pick("bearer_token")
            .or_else(|| pick("bearerToken"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let trusted = pick("trusted").and_then(Value::as_bool);
        let config = match server {
            McpServer::Stdio(stdio) => {
                if !Path::new(&stdio.command).is_absolute() {
                    return Err(Error::invalid_params()
                        .data("stdio MCP server command must be an absolute path"));
                }
                McpServerConfig {
                    name: stdio.name,
                    transport: "stdio".to_string(),
                    command: stdio.command.to_string_lossy().to_string(),
                    args: stdio.args,
                    cwd: None,
                    env: stdio
                        .env
                        .into_iter()
                        .map(|item| (item.name, item.value))
                        .collect::<BTreeMap<_, _>>(),
                    url: None,
                    headers: BTreeMap::new(),
                    bearer_token: bearer_token.clone(),
                    timeout_ms,
                    enabled: true,
                    trusted,
                    disabled_tools: Vec::new(),
                }
            }
            McpServer::Http(http) => McpServerConfig {
                name: http.name,
                transport: "streamable_http".to_string(),
                command: String::new(),
                args: Vec::new(),
                cwd: None,
                env: BTreeMap::new(),
                url: Some(http.url),
                headers: http
                    .headers
                    .into_iter()
                    .map(|item| (item.name, item.value))
                    .collect::<BTreeMap<_, _>>(),
                bearer_token: bearer_token.clone(),
                timeout_ms,
                enabled: true,
                trusted,
                disabled_tools: Vec::new(),
            },
            McpServer::Sse(sse) => McpServerConfig {
                name: sse.name,
                transport: "sse".to_string(),
                command: String::new(),
                args: Vec::new(),
                cwd: None,
                env: BTreeMap::new(),
                url: Some(sse.url),
                headers: sse
                    .headers
                    .into_iter()
                    .map(|item| (item.name, item.value))
                    .collect::<BTreeMap<_, _>>(),
                bearer_token,
                timeout_ms,
                enabled: true,
                trusted,
                disabled_tools: Vec::new(),
            },
            other => {
                return Err(Error::invalid_params()
                    .data(format!("unsupported ACP MCP server transport: {other:?}")));
            }
        };
        converted.push(config);
    }
    Ok(converted)
}

fn system_prompt_append(prompt: Option<&SystemPrompt>) -> Result<Option<String>> {
    let Some(prompt) = prompt else {
        return Ok(None);
    };
    let mode = match &prompt.mode {
        SystemPromptMode::Append => "append",
        SystemPromptMode::Override => "override",
        SystemPromptMode::Other(other) => {
            return Err(
                Error::invalid_params().data(format!("unsupported systemPrompt mode `{other}`"))
            );
        }
        _ => {
            return Err(Error::invalid_params().data("unsupported systemPrompt mode"));
        }
    };
    let mut blocks = Vec::new();
    for block in &prompt.content {
        match block {
            ContentBlock::Text(text) => blocks.push(text.text.clone()),
            _ => {
                return Err(
                    Error::invalid_params().data("systemPrompt only accepts text content blocks")
                );
            }
        }
    }
    parse_system_prompt_blocks(mode, blocks)
        .map(Some)
        .map_err(|message| Error::invalid_params().data(message))
}

fn prompt_text(prompt: &[ContentBlock]) -> Result<String> {
    let mut parts = Vec::new();
    for block in prompt {
        match block {
            ContentBlock::Text(text) => parts.push(text.text.clone()),
            other => {
                return Err(Error::invalid_params().data(format!(
                    "unsupported prompt content block: {other:?}; this agent accepts text blocks only"
                )));
            }
        }
    }
    if parts.is_empty() {
        return Err(Error::invalid_params().data("prompt must contain text"));
    }
    Ok(parts.join("\n"))
}
