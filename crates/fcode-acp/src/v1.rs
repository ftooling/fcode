// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! ACP v1 agent connection.

use std::sync::Arc;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    AgentCapabilities, CancelNotification, CloseSessionRequest, CloseSessionResponse, ContentBlock,
    ContentChunk, InitializeRequest, InitializeResponse, NewSessionRequest, NewSessionResponse,
    PromptRequest, PromptResponse, SessionNotification, SessionUpdate, StopReason, TextContent,
};
use agent_client_protocol::v1::{ConnectionTo, Responder};
use agent_client_protocol::{
    Agent, Client, ConnectTo, Error, Result, on_receive_notification, on_receive_request,
};
use uuid::Uuid;

use crate::executor::{CancelToken, PromptContext, PromptExecutor, Stop};
use crate::sessions::{
    PromptStart, SessionRegistry, busy_error, canonical_workspace, session_error,
};

/// Serve one ACP v1 connection over `transport`.
pub async fn serve_with_transport<T>(transport: T, executor: Arc<dyn PromptExecutor>) -> Result<()>
where
    T: ConnectTo<Agent> + Send + 'static,
{
    let sessions = Arc::new(SessionRegistry::default());
    Agent
        .v1()
        .name("fcode-acp-v1")
        .on_receive_request(
            async move |request: InitializeRequest,
                        responder: Responder<InitializeResponse>,
                        _connection: ConnectionTo<Client>| {
                if request.protocol_version != ProtocolVersion::V1 {
                    return responder.respond_with_error(Error::invalid_params().data(format!(
                        "this endpoint supports ACP v1 only, got {}",
                        request.protocol_version.as_u16()
                    )));
                }
                responder.respond(
                    InitializeResponse::new(ProtocolVersion::V1)
                        .agent_capabilities(AgentCapabilities::new())
                        .agent_info(agent_client_protocol::v1::schema::Implementation::new(
                            "fcode",
                            fcode_protocol::PROTOCOL_VERSION,
                        )),
                )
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
                    let session_id = sessions.create(cwd);
                    responder.respond(NewSessionResponse::new(session_id))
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
                            connection: ConnectionTo<Client>| {
                    let session_id = request.session_id.to_string();
                    let (cwd, cancel) = match sessions.begin_prompt(&session_id) {
                        PromptStart::Ready { cwd, cancel } => (cwd, cancel),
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
                    let context = PromptContext {
                        session_id: session_id.clone(),
                        cwd,
                        text,
                        cancel: Arc::clone(&cancel),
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
                async move |request: CloseSessionRequest,
                            responder: Responder<CloseSessionResponse>,
                            _connection: ConnectionTo<Client>| {
                    sessions.close(&request.session_id);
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

async fn execute_turn(
    executor: Arc<dyn PromptExecutor>,
    sessions: Arc<SessionRegistry>,
    request: PromptRequest,
    responder: Responder<PromptResponse>,
    connection: ConnectionTo<Client>,
    context: PromptContext,
    cancel: Arc<CancelToken>,
) -> Result<()> {
    let session_id = request.session_id.to_string();
    let mut task = tokio::task::spawn_blocking(move || executor.execute(&context));
    let reply = tokio::select! {
        result = &mut task => match result {
            Ok(Ok(reply)) => reply,
            Ok(Err(error)) => {
                let result = responder
                    .respond_with_error(Error::internal_error().data(error.to_string()));
                sessions.finish_prompt(&session_id, &cancel);
                return result;
            }
            Err(error) => {
                let result = responder.respond_with_error(
                    Error::internal_error().data(format!("executor task failed: {error}")),
                );
                sessions.finish_prompt(&session_id, &cancel);
                return result;
            }
        },
        () = cancel.cancelled() => {
            // Answer the client promptly, but keep the foreground slot until
            // the cooperative executor has actually exited.
            let result = responder.respond(PromptResponse::new(StopReason::Cancelled));
            let _ = task.await;
            sessions.finish_prompt(&session_id, &cancel);
            return result;
        }
    };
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
        let message_id = Uuid::new_v4().to_string();
        if let Err(error) = connection.send_notification(SessionNotification::new(
            request.session_id.clone(),
            SessionUpdate::AgentMessageChunk(
                ContentChunk::new(ContentBlock::Text(TextContent::new(reply.text))).message_id(
                    agent_client_protocol::v1::schema::MessageId::new(message_id),
                ),
            ),
        )) {
            let result = responder.respond_with_error(error);
            sessions.finish_prompt(&session_id, &cancel);
            return result;
        }
    }
    // Keep turn ownership through response delivery. The next prompt starts
    // only after this turn's client-visible state is complete.
    let result = responder.respond(PromptResponse::new(stop_reason));
    sessions.finish_prompt(&session_id, &cancel);
    result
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
