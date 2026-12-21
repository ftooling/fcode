// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! ACP v2 (preview) agent connection.

use std::sync::Arc;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v2::schema::{
    AgentCapabilities, AgentMessage, CancelSessionNotification, CloseSessionRequest,
    CloseSessionResponse, ContentBlock, IdleStateUpdate, Implementation, InitializeRequest,
    InitializeResponse, MessageId, NewSessionRequest, NewSessionResponse, PromptRequest,
    PromptResponse, RunningStateUpdate, SessionCapabilities, SessionUpdate, StateUpdate,
    StopReason, TextContent, UpdateSessionNotification, UserMessage,
};
use agent_client_protocol::v2::{ConnectionTo, Responder};
use agent_client_protocol::{
    Agent, ConnectTo, Error, Result, on_receive_notification, on_receive_request,
};
use uuid::Uuid;

use crate::executor::{CancelToken, PromptContext, PromptExecutor, Stop};
use crate::sessions::{PromptStart, SessionRegistry, busy_error, canonical_workspace};

/// Serve one ACP v2 connection over `transport`.
pub async fn serve_with_transport<T>(transport: T, executor: Arc<dyn PromptExecutor>) -> Result<()>
where
    T: ConnectTo<Agent> + Send + 'static,
{
    let sessions = Arc::new(SessionRegistry::default());
    Agent
        .v2()
        .name("fcode-acp-v2")
        .on_receive_request(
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
                responder.respond(
                    InitializeResponse::new(
                        ProtocolVersion::V2,
                        Implementation::new("fcode", fcode_protocol::PROTOCOL_VERSION),
                    )
                    .capabilities(AgentCapabilities::new().session(SessionCapabilities::new())),
                )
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
                    let raw = sessions.create_id(cwd);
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
                async move |request: PromptRequest,
                            responder: Responder<PromptResponse>,
                            connection: ConnectionTo<agent_client_protocol::Client>| {
                    let session_id = request.session_id.to_string();
                    let (cwd, cancel) = match sessions.begin_prompt(&session_id) {
                        PromptStart::Ready { cwd, cancel } => (cwd, cancel),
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
                async move |request: CloseSessionRequest,
                            responder: Responder<CloseSessionResponse>,
                            _connection: ConnectionTo<agent_client_protocol::Client>| {
                    sessions.close_str(&request.session_id.to_string());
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
    context: PromptContext,
    cancel: Arc<CancelToken>,
    user_message_id: MessageId,
) -> Result<()> {
    let session_id = request.session_id.to_string();
    let mut task = tokio::task::spawn_blocking(move || executor.execute(&context));
    let reply = tokio::select! {
        result = &mut task => match result {
            Ok(Ok(reply)) => reply,
            Ok(Err(error)) => {
                let idle = send_idle(&connection, &request, None);
                let response = responder
                    .respond_with_error(Error::internal_error().data(error.to_string()));
                sessions.finish_prompt(&session_id, &cancel);
                idle?;
                return response;
            }
            Err(error) => {
                let idle = send_idle(&connection, &request, None);
                let response = responder.respond_with_error(
                    Error::internal_error().data(format!("executor task failed: {error}")),
                );
                sessions.finish_prompt(&session_id, &cancel);
                idle?;
                return response;
            }
        },
        () = cancel.cancelled() => {
            // The prompt response and terminal idle state are sent before the
            // slot is released, but the slot stays owned until the executor
            // has actually observed cancellation and returned.
            let result = finish_cancelled(
                &connection,
                &request,
                user_message_id,
                responder,
            );
            let _ = task.await;
            sessions.finish_prompt(&session_id, &cancel);
            return result;
        }
    };
    let cancelled = cancel.is_cancelled() || reply.stop == Stop::Cancelled;
    if cancelled {
        let result = finish_cancelled(&connection, &request, user_message_id, responder);
        sessions.finish_prompt(&session_id, &cancel);
        return result;
    }
    if !reply.text.is_empty() {
        let agent_message_id = MessageId::new(Uuid::new_v4().to_string());
        if let Err(error) = connection.send_notification(UpdateSessionNotification::new(
            request.session_id.clone(),
            SessionUpdate::AgentMessage(
                AgentMessage::new(agent_message_id)
                    .content(vec![ContentBlock::Text(TextContent::new(reply.text))]),
            ),
        )) {
            let idle = send_idle(&connection, &request, None);
            let response = responder.respond_with_error(error);
            sessions.finish_prompt(&session_id, &cancel);
            idle?;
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
