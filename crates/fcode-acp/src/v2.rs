// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! ACP v2 (preview) agent connection.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v2::schema::{
    AgentCapabilities, AgentMessage, AuthMethod, AuthMethodTerminal, CancelSessionNotification,
    CloseSessionRequest, CloseSessionResponse, ContentBlock, ContentChunk, ErrorStopReason,
    IdleStateUpdate, Implementation, InitializeRequest, InitializeResponse, LoginAuthRequest,
    LoginAuthResponse, LogoutAuthRequest, LogoutAuthResponse, McpCapabilities, McpHttpCapabilities,
    McpServer, McpStdioCapabilities, MessageId, NewSessionRequest, NewSessionResponse,
    PromptRequest, PromptResponse, RunningStateUpdate, SessionCapabilities,
    SessionSystemPromptCapabilities, SessionUpdate, StateUpdate, StopReason, SystemPrompt,
    TextContent, ToolCallId, ToolCallStatus, ToolCallUpdate, UpdateSessionNotification,
    UsageUpdate, UserMessage,
};
use agent_client_protocol::v2::{ConnectionTo, Responder};
use agent_client_protocol::{
    Agent, ConnectTo, Error, Result, on_receive_notification, on_receive_request,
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
use crate::sessions::{PromptStart, SessionRegistry, busy_error, canonical_workspace};

/// Serve one ACP v2 connection over `transport`.
pub async fn serve_with_transport<T>(transport: T, executor: Arc<dyn PromptExecutor>) -> Result<()>
where
    T: ConnectTo<Agent> + Send + 'static,
{
    let sessions = Arc::new(SessionRegistry::default());
    let terminal_auth = Arc::new(AtomicBool::new(false));
    let logged_out = Arc::new(AtomicBool::new(false));
    Agent
        .v2()
        .name("fcode-acp-v2")
        .on_receive_request(
            {
                let terminal_auth = Arc::clone(&terminal_auth);
                async move |request: InitializeRequest,
                            responder: Responder<InitializeResponse>,
                            _connection: ConnectionTo<agent_client_protocol::Client>| {
                    if request.protocol_version != ProtocolVersion::V2 {
                        return responder.respond_with_error(Error::from(
                            agent_client_protocol::v2::schema::Error::unsupported_protocol_version(
                                request.protocol_version,
                                &[ProtocolVersion::V2],
                            ),
                        ));
                    }
                    let terminal_enabled = request
                        .capabilities
                        .auth
                        .as_ref()
                        .and_then(|auth| auth.terminal.as_ref())
                        .is_some();
                    terminal_auth.store(terminal_enabled, Ordering::SeqCst);
                    let capabilities = AgentCapabilities::new().session(
                        SessionCapabilities::new()
                            .mcp(
                                McpCapabilities::new()
                                    .stdio(McpStdioCapabilities::new())
                                    .http(McpHttpCapabilities::new()),
                            )
                            .system_prompt(SessionSystemPromptCapabilities::new()),
                    );
                    responder.respond(
                        InitializeResponse::new(
                            ProtocolVersion::V2,
                            Implementation::new("fcode", fcode_protocol::PROTOCOL_VERSION),
                        )
                        .capabilities(capabilities)
                        .auth_methods(advertised_auth_methods(terminal_enabled)),
                    )
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: LoginAuthRequest,
                        responder: Responder<LoginAuthResponse>,
                        _connection: ConnectionTo<agent_client_protocol::Client>| {
                responder.respond_with_error(Error::invalid_params().data(format!(
                    "authentication method `{}` does not support auth/login; terminal setup runs outside the connection",
                    request.method_id.0
                )))
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let logged_out = Arc::clone(&logged_out);
                async move |_request: LogoutAuthRequest,
                            responder: Responder<LogoutAuthResponse>,
                            _connection: ConnectionTo<agent_client_protocol::Client>| {
                    // Terminate this connection's authenticated state without
                    // deleting the stored provider configuration; a new
                    // connection picks up the configured model again.
                    logged_out.store(true, Ordering::SeqCst);
                    responder.respond(LogoutAuthResponse::new())
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let sessions = Arc::clone(&sessions);
                async move |request: NewSessionRequest,
                            responder: Responder<NewSessionResponse>,
                            connection: ConnectionTo<agent_client_protocol::Client>| {
                    let cwd = match canonical_workspace(
                        <agent_client_protocol::v2::schema::AbsolutePath as AsRef<
                            std::path::Path,
                        >>::as_ref(&request.cwd)
                        .to_path_buf(),
                    ) {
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
                        return responder.respond_with_error(
                            Error::invalid_params().data(message),
                        );
                    }
                    let raw = sessions.create_id_with_config(cwd, config);
                    let session_id = agent_client_protocol::v2::schema::SessionId::new(raw);
                    responder.respond(NewSessionResponse::new(session_id.clone()))?;
                    connection.send_notification(UpdateSessionNotification::new(
                        session_id,
                        SessionUpdate::StateUpdate(StateUpdate::Idle(IdleStateUpdate::new())),
                    ))
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            {
                let sessions = Arc::clone(&sessions);
                let executor = Arc::clone(&executor);
                let terminal_auth = Arc::clone(&terminal_auth);
                let logged_out = Arc::clone(&logged_out);
                async move |request: PromptRequest,
                            responder: Responder<PromptResponse>,
                            connection: ConnectionTo<agent_client_protocol::Client>| {
                    let terminal_enabled = terminal_auth.load(Ordering::SeqCst);
                    let logged_out = logged_out.load(Ordering::SeqCst);
                    let session_id = request.session_id.to_string();
                    let (cwd, cancel, config) = match sessions.begin_prompt(&session_id) {
                        PromptStart::Ready {
                            cwd,
                            cancel,
                            config,
                        } => (cwd, cancel, config),
                        PromptStart::Busy => return responder.respond_with_error(busy_error()),
                        PromptStart::NotFound => {
                            return responder.respond_with_error(Error::from(
                                agent_client_protocol::v2::schema::Error::session_not_found(
                                    request.session_id.clone(),
                                ),
                            ));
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
                            return responder.respond_with_error(
                                Error::invalid_params().data(message),
                            );
                        }
                    };
                    if logged_out || !executor.is_ready() {
                        sessions.finish_prompt(&session_id, &cancel);
                        return responder
                            .respond_with_error(auth_required_error(terminal_enabled));
                    }
                    let user_message_id = MessageId::new(Uuid::new_v4().to_string());
                    let opening = [
                        SessionUpdate::StateUpdate(StateUpdate::Running(
                            RunningStateUpdate::new(),
                        )),
                        SessionUpdate::UserMessage(
                            UserMessage::new(user_message_id.clone())
                                .content(vec![ContentBlock::Text(TextContent::new(text.clone()))]),
                        ),
                    ];
                    for update in opening {
                        if let Err(error) = connection.send_notification(
                            UpdateSessionNotification::new(request.session_id.clone(), update),
                        ) {
                            sessions.finish_prompt(&session_id, &cancel);
                            return responder.respond_with_error(error);
                        }
                    }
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
                            user_message_id,
                            terminal_enabled,
                        )
                        .await
                        {
                            eprintln!("fcode-acp v2: prompt task ended with {error}");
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
                            _connection: ConnectionTo<agent_client_protocol::Client>| {
                    let raw = request.session_id.to_string();
                    sessions.close_str(&raw);
                    executor.close_session(&raw);
                    responder.respond(CloseSessionResponse::new())
                }
            },
            on_receive_request!(),
        )
        .on_receive_notification(
            {
                let sessions = Arc::clone(&sessions);
                async move |notification: CancelSessionNotification,
                            _connection: ConnectionTo<agent_client_protocol::Client>| {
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
    connection: ConnectionTo<agent_client_protocol::Client>,
    mut context: PromptContext,
    cancel: Arc<CancelToken>,
    user_message_id: MessageId,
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
                if let Err(error) = send_v2_event(&connection, &request.session_id, &streamed, event) {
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
                // The prompt response resolves first so the waiting client is not
                // held back, but the cancelled Idle state update must not precede
                // the flushed content: ACP v2 orders produced content ahead of the
                // idle that reports the cancellation, and clients may stop reading
                // content once idle arrived. Join the executor, flush its queued
                // stream, and only then publish the cancelled idle and release the
                // slot.
                let responded = responder.respond(PromptResponse::new(user_message_id));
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
                    let _ = send_v2_event(&connection, &request.session_id, &streamed, event);
                }
                let result = match responded {
                    Ok(()) => {
                        let _ = send_idle(&connection, &request, Some(StopReason::Cancelled));
                        Ok(())
                    }
                    Err(error) => Err(error),
                };
                sessions.finish_prompt(&session_id, &cancel);
                return result;
            }
            Exit::SendError(error) => {
                // A failed client notification must not leave a detached executor
                // running after the prompt slot is released.
                let _ = task.await;
                let _ = send_idle(&connection, &request, None);
                let response = responder.respond_with_error(error);
                sessions.finish_prompt(&session_id, &cancel);
                return response;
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
                    let _ = send_v2_event(&connection, &request.session_id, &streamed, event);
                }
                match error {
                    crate::executor::ExecutorError::Unconfigured => {
                        // The user message was already inserted. ACP v2 requires
                        // the prompt response to stay successful and carries the
                        // failure in the terminal idle state instead.
                        let protocol_error: agent_client_protocol::v2::schema::Error =
                            auth_required_error(terminal_enabled).into();
                        let stop = StopReason::Error(ErrorStopReason::new().error(protocol_error));
                        let responded = responder.respond(PromptResponse::new(user_message_id));
                        let result = match responded {
                            Ok(()) => send_idle(&connection, &request, Some(stop)),
                            Err(error) => Err(error),
                        };
                        sessions.finish_prompt(&session_id, &cancel);
                        return result;
                    }
                    other => {
                        let _ = send_idle(&connection, &request, None);
                        let protocol_error = Error::internal_error().data(other.to_string());
                        let response = responder.respond_with_error(protocol_error);
                        sessions.finish_prompt(&session_id, &cancel);
                        return response;
                    }
                }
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
        if let Err(error) = send_v2_event(&connection, &request.session_id, &streamed, event) {
            let _ = send_idle(&connection, &request, None);
            let response = responder.respond_with_error(error);
            sessions.finish_prompt(&session_id, &cancel);
            return response;
        }
    }
    let cancelled = cancel.is_cancelled() || reply.stop == Stop::Cancelled;
    if cancelled {
        let result = finish_cancelled(&connection, &request, user_message_id, responder);
        sessions.finish_prompt(&session_id, &cancel);
        return result;
    }
    if !reply.text.is_empty() {
        // The journal reply is authoritative. Suppress it only when the stream
        // delivered exactly that text; a shorter stream gets the missing tail
        // under the streamed message id, and a divergent stream gets the whole
        // reply. Losing part of the answer is never acceptable.
        let pending = match streamed.missing(&reply.text) {
            crate::executor::MissingReply::Complete => None,
            crate::executor::MissingReply::Tail { message_id, text } => {
                Some(SessionUpdate::AgentMessageChunk(ContentChunk::new(
                    ContentBlock::Text(TextContent::new(text)),
                    MessageId::new(message_id),
                )))
            }
            crate::executor::MissingReply::Whole => Some(SessionUpdate::AgentMessage(
                AgentMessage::new(MessageId::new(Uuid::new_v4().to_string())).content(vec![
                    ContentBlock::Text(TextContent::new(reply.text.clone())),
                ]),
            )),
        };
        if let Some(update) = pending
            && let Err(error) = connection.send_notification(UpdateSessionNotification::new(
                request.session_id.clone(),
                update,
            ))
        {
            let _ = send_idle(&connection, &request, None);
            let response = responder.respond_with_error(error);
            sessions.finish_prompt(&session_id, &cancel);
            return response;
        }
    }
    let stop_reason = match reply.stop {
        Stop::EndTurn => StopReason::EndTurn,
        Stop::Refusal => StopReason::Refusal,
        Stop::Cancelled => StopReason::Cancelled,
    };
    // Deliver the acknowledgement and terminal idle state before releasing the
    // foreground slot, so a later prompt cannot interleave `Running`.
    responder.respond(PromptResponse::new(user_message_id))?;
    let idle = send_idle(&connection, &request, Some(stop_reason));
    sessions.finish_prompt(&session_id, &cancel);
    idle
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

fn meta_map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn send_v2_event(
    connection: &ConnectionTo<agent_client_protocol::Client>,
    session_id: &agent_client_protocol::v2::schema::SessionId,
    streamed: &crate::executor::StreamReplay,
    event: ExecutorEvent,
) -> Result<()> {
    let update = match event {
        ExecutorEvent::AssistantDelta { turn_id, text, .. } => {
            SessionUpdate::AgentMessageChunk(ContentChunk::new(
                ContentBlock::Text(TextContent::new(text)),
                MessageId::new(streamed.message_id(&turn_id)),
            ))
        }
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
            SessionUpdate::ToolCallUpdate(
                ToolCallUpdate::new(ToolCallId::new(call_id))
                    .name(tool.clone())
                    .title(tool)
                    .status(ToolCallStatus::InProgress)
                    .raw_input(arguments)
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
            let meta = json!({
                "fcode_event": "tool_call_completed",
                "turn_id": turn_id,
                "tool": tool,
                "ok": ok,
                "duration_ms": duration_ms,
            });
            SessionUpdate::ToolCallUpdate(
                ToolCallUpdate::new(ToolCallId::new(call_id))
                    .status(if ok {
                        ToolCallStatus::Completed
                    } else {
                        ToolCallStatus::Failed
                    })
                    .raw_output(raw_output)
                    .meta(meta_map(meta)),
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
            SessionUpdate::UsageUpdate(
                UsageUpdate::new()
                    .used(usage.input_tokens)
                    .size(0u64)
                    .meta(meta_map(meta)),
            )
        }
    };
    connection.send_notification(UpdateSessionNotification::new(session_id.clone(), update))
}

fn send_idle(
    connection: &ConnectionTo<agent_client_protocol::Client>,
    request: &PromptRequest,
    stop: Option<StopReason>,
) -> Result<()> {
    connection.send_notification(UpdateSessionNotification::new(
        request.session_id.clone(),
        SessionUpdate::StateUpdate(StateUpdate::Idle(IdleStateUpdate::new().stop_reason(stop))),
    ))
}

fn finish_cancelled(
    connection: &ConnectionTo<agent_client_protocol::Client>,
    request: &PromptRequest,
    user_message_id: MessageId,
    responder: Responder<PromptResponse>,
) -> Result<()> {
    responder.respond(PromptResponse::new(user_message_id))?;
    send_idle(connection, request, Some(StopReason::Cancelled))
}

fn convert_mcp_servers(servers: Vec<McpServer>) -> Result<Vec<McpServerConfig>> {
    let mut converted = Vec::new();
    for server in servers {
        let value = serde_json::to_value(&server)
            .map_err(|error| Error::invalid_params().data(error.to_string()))?;
        let kind = value["type"].as_str().unwrap_or("stdio");
        let name = value["name"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string();
        if name.is_empty() {
            return Err(Error::invalid_params().data("MCP server name is required"));
        }
        let map = |key: &str| -> BTreeMap<String, String> {
            value[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    Some((
                        item.get("name")?.as_str()?.to_string(),
                        item.get("value")?.as_str()?.to_string(),
                    ))
                })
                .collect()
        };
        let pick = |key: &str| {
            value
                .get("_meta")
                .and_then(|meta| meta.get(key))
                .or_else(|| value.get(key))
        };
        let timeout_ms = pick("timeout_ms")
            .or_else(|| pick("timeoutMs"))
            .and_then(Value::as_u64);
        let bearer_token = pick("bearer_token")
            .or_else(|| pick("bearerToken"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let trusted = pick("trusted").and_then(Value::as_bool);
        let config = match kind {
            "stdio" => {
                let command = value["command"].as_str().unwrap_or_default().to_string();
                if command.is_empty() || !Path::new(&command).is_absolute() {
                    return Err(Error::invalid_params()
                        .data("stdio MCP server command must be an absolute path"));
                }
                McpServerConfig {
                    name,
                    transport: "stdio".to_string(),
                    command,
                    args: value["args"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                    cwd: None,
                    env: map("env"),
                    url: None,
                    headers: BTreeMap::new(),
                    bearer_token: bearer_token.clone(),
                    timeout_ms,
                    enabled: true,
                    trusted,
                    disabled_tools: Vec::new(),
                }
            }
            "http" | "sse" => McpServerConfig {
                name,
                transport: if kind == "http" {
                    "streamable_http".to_string()
                } else {
                    "sse".to_string()
                },
                command: String::new(),
                args: Vec::new(),
                cwd: None,
                env: BTreeMap::new(),
                url: value["url"].as_str().map(str::to_string),
                headers: map("headers"),
                bearer_token,
                timeout_ms,
                enabled: true,
                trusted,
                disabled_tools: Vec::new(),
            },
            other => {
                return Err(Error::invalid_params()
                    .data(format!("unsupported ACP MCP server transport `{other}`")));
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
    let value = serde_json::to_value(prompt)
        .map_err(|error| Error::invalid_params().data(error.to_string()))?;
    let mode = value["mode"].as_str().unwrap_or("append").to_string();
    let mut blocks = Vec::new();
    for block in value["content"].as_array().into_iter().flatten() {
        if block["type"].as_str() == Some("text")
            && let Some(text) = block["text"].as_str()
        {
            blocks.push(text.to_string());
            continue;
        }
        return Err(Error::invalid_params().data("systemPrompt only accepts text content blocks"));
    }
    parse_system_prompt_blocks(&mode, blocks)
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
