// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Newline-delimited JSON IPC over UDS (Unix) or a Named Pipe (Windows).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fcode_core::EngineNotification;
use fcode_protocol::{
    Capabilities, ClientKind, ClientRequest, ErrorCode, HelloResponse, IpcFrame, ProtocolError,
    ServerNotification, ServerResponse,
};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

use crate::state::DaemonState;

fn core_error(error: fcode_core::CoreError) -> ProtocolError {
    error.protocol_error()
}

fn protocol_error(id: u64, code: ErrorCode, message: impl Into<String>) -> IpcFrame {
    IpcFrame::Response {
        request_id: id,
        response: ServerResponse::Error(ProtocolError::new(code, message)),
    }
}

async fn handle_request(
    state: &DaemonState,
    request_id: u64,
    request: ClientRequest,
) -> Option<IpcFrame> {
    let response = match request {
        ClientRequest::Hello(_) => {
            return Some(protocol_error(
                request_id,
                ErrorCode::InvalidRequest,
                "hello is only valid as the first frame",
            ));
        }
        ClientRequest::StartSession {
            cwd,
            model,
            title,
            prompt,
        } => match state
            .engine
            .start_session(fcode_core::StartSessionRequest {
                cwd,
                model,
                title,
                prompt,
                options: fcode_core::SessionOptions::default(),
            })
            .await
        {
            Ok(started) => {
                let _ = crate::hooks::dispatch_session_start_for_session(
                    state,
                    started.summary.id,
                    "ipc",
                    None,
                )
                .await;
                ServerResponse::SessionStarted {
                    session_id: started.summary.id,
                    turn_id: started.turn_id,
                    seq: started.summary.last_seq,
                }
            }
            Err(error) => {
                ServerResponse::Error(ProtocolError::new(ErrorCode::Internal, error.to_string()))
            }
        },
        ClientRequest::ResumeSession { session_id } => match state.engine.snapshot(session_id) {
            Ok(snapshot) => ServerResponse::SessionStarted {
                session_id,
                turn_id: None,
                seq: snapshot.summary.last_seq,
            },
            Err(error) => {
                ServerResponse::Error(ProtocolError::new(ErrorCode::NotFound, error.to_string()))
            }
        },
        ClientRequest::SubmitPrompt {
            session_id,
            turn_id,
            text,
        } => {
            if let Err(error) = state.ensure_prompt_environment_ready(session_id) {
                ServerResponse::Error(core_error(error))
            } else {
                match state.engine.begin_prompt(session_id, turn_id, &text) {
                    Ok(ticket) => {
                        let prompt_turn_id = ticket.turn_id();
                        let _ = crate::hooks::dispatch_prompt_sent_for_session(
                            state,
                            session_id,
                            prompt_turn_id,
                            &text,
                            0,
                        )
                        .await;
                        let engine = Arc::clone(&state.engine);
                        tokio::spawn(async move {
                            if let Err(error) = engine.run_ticket(ticket, text).await {
                                tracing::debug!(%error, "prompt turn failed");
                            }
                        });
                        ServerResponse::Ack {
                            session_id: Some(session_id),
                            seq: None,
                        }
                    }
                    Err(error) => ServerResponse::Error(core_error(error)),
                }
            }
        }
        ClientRequest::ListSessions { limit } => {
            match state.engine.list_sessions(limit.unwrap_or(50)) {
                Ok(sessions) => ServerResponse::Sessions { sessions },
                Err(error) => ServerResponse::Error(ProtocolError::new(
                    ErrorCode::Internal,
                    error.to_string(),
                )),
            }
        }
        ClientRequest::GetEvents {
            session_id,
            after_seq,
            limit,
        } => match state
            .engine
            .events(session_id, after_seq.unwrap_or(0), limit.unwrap_or(100))
        {
            Ok(events) => {
                let last_seq = events.last().map(|event| event.seq);
                let has_more = state
                    .engine
                    .has_events_after(session_id, last_seq.unwrap_or(after_seq.unwrap_or(0)))
                    .unwrap_or(false);
                ServerResponse::Events {
                    session_id,
                    events,
                    next_seq: has_more.then_some(last_seq).flatten(),
                    has_more,
                }
            }
            Err(error) => {
                ServerResponse::Error(ProtocolError::new(ErrorCode::NotFound, error.to_string()))
            }
        },
        ClientRequest::CancelTurn {
            session_id,
            turn_id,
        } => {
            let cancelled = state.engine.cancel_turn(session_id, turn_id);
            ServerResponse::Ack {
                session_id: Some(session_id),
                seq: cancelled.then_some(0),
            }
        }
        ClientRequest::ResolveApproval {
            session_id,
            approval_id,
            decision,
        } => match state.approvals.resolve(session_id, approval_id, decision) {
            Ok(()) => ServerResponse::Ack {
                session_id: Some(session_id),
                seq: None,
            },
            Err(message) => {
                ServerResponse::Error(ProtocolError::new(ErrorCode::InvalidRequest, message))
            }
        },
        ClientRequest::Ping { nonce } => ServerResponse::Pong { nonce },
        ClientRequest::Shutdown { force: _ } => {
            return Some(IpcFrame::Response {
                request_id,
                response: ServerResponse::ShuttingDown,
            });
        }
    };
    Some(IpcFrame::Response {
        request_id,
        response,
    })
}

async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    frame: &IpcFrame,
) -> std::io::Result<()> {
    let encoded = serde_json::to_string(frame).map_err(std::io::Error::other)?;
    writer.write_all(encoded.as_bytes()).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await
}

/// Serve one IPC peer until EOF or shutdown.
///
/// # Errors
///
/// Returns an I/O error when the stream fails.
pub async fn serve_connection<S>(
    stream: S,
    state: DaemonState,
    shutdown: CancellationToken,
    daemon_shutdown: CancellationToken,
    forced_shutdown: CancellationToken,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (reader, mut writer) = tokio::io::split(stream);
    let mut lines = BufReader::new(reader).lines();
    let mut events = state.engine.subscribe();
    let mut hello_done = false;
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line? else { break };
                if line.trim().is_empty() { continue; }
                let frame: IpcFrame = match serde_json::from_str(&line) {
                    Ok(frame) => frame,
                    Err(error) => {
                        write_frame(&mut writer, &protocol_error(0, ErrorCode::InvalidRequest, error.to_string())).await?;
                        continue;
                    }
                };
                match frame {
                    IpcFrame::Request { request_id, request } => {
                        if !hello_done {
                            if let ClientRequest::Hello(hello) = &request {
                                if hello.protocol_version.is_empty() {
                                    write_frame(&mut writer, &protocol_error(request_id, ErrorCode::InvalidRequest, "protocol_version must not be empty")).await?;
                                    break;
                                }
                                if hello.protocol_version != fcode_protocol::PROTOCOL_VERSION {
                                    write_frame(&mut writer, &protocol_error(request_id, ErrorCode::UnsupportedVersion, format!("supported protocol is {}", fcode_protocol::PROTOCOL_VERSION))).await?;
                                    continue;
                                }
                                hello_done = true;
                                write_frame(&mut writer, &IpcFrame::Response {
                                    request_id,
                                    response: ServerResponse::Hello(HelloResponse {
                                        protocol_version: fcode_protocol::PROTOCOL_VERSION.to_string(),
                                        daemon_version: fcode_protocol::PROTOCOL_VERSION.to_string(),
                                        capabilities: Capabilities {
                                            streaming: true,
                                            approvals: true,
                                            acp: false,
                                            mcp: false,
                                            desktop: false,
                                        },
                                    }),
                                }).await?;
                                continue;
                            }
                            write_frame(&mut writer, &protocol_error(request_id, ErrorCode::InvalidRequest, "hello must be the first request")).await?;
                            continue;
                        }
                        if let Err(error) = request.validate() {
                            write_frame(&mut writer, &IpcFrame::Response { request_id, response: ServerResponse::Error(error) }).await?;
                            continue;
                        }
                        let shutdown_requested = match request {
                            ClientRequest::Shutdown { force } => Some(force),
                            _ => None,
                        };
                        if let Some(response) = handle_request(&state, request_id, request).await {
                            write_frame(&mut writer, &response).await?;
                        }
                        if let Some(force) = shutdown_requested {
                            shutdown.cancel();
                            daemon_shutdown.cancel();
                            if force {
                                forced_shutdown.cancel();
                            }
                            break;
                        }
                    }
                    _ => {
                        write_frame(&mut writer, &protocol_error(0, ErrorCode::InvalidRequest, "client must send requests")).await?;
                    }
                }
            }
            notification = events.recv() => {
                if !hello_done {
                    continue;
                }
                match notification {
                    Ok(EngineNotification::Event(update)) => {
                        if write_frame(&mut writer, &IpcFrame::Event { event: update.event }).await.is_err() { break; }
                    }
                    Ok(EngineNotification::EventBatch { events, .. }) => {
                        for event in events {
                            if write_frame(&mut writer, &IpcFrame::Event { event }).await.is_err() { break; }
                        }
                    }
                    Ok(EngineNotification::Status(summary)) => {
                        let frame = IpcFrame::Notification { notification: ServerNotification::SessionStatusChanged { session_id: summary.id, status: summary.status } };
                        if write_frame(&mut writer, &frame).await.is_err() { break; }
                    }
                    Ok(EngineNotification::Delta {
                        session_id,
                        turn_id,
                        text,
                        ..
                    }) => {
                        if !text.is_empty() {
                            let frame = IpcFrame::Notification {
                                notification: ServerNotification::AssistantDelta {
                                    session_id,
                                    turn_id,
                                    text,
                                },
                            };
                            if write_frame(&mut writer, &frame).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            () = shutdown.cancelled() => break,
        }
    }
    Ok(())
}

/// Resolve the IPC socket path for the current platform.
#[must_use]
pub fn default_socket_path() -> PathBuf {
    let profile = fcode_protocol::profile::active_profile();
    #[cfg(unix)]
    {
        let app_dir = profile.app_name("fcode");
        if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
            return PathBuf::from(runtime).join(app_dir).join("daemon.sock");
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
        PathBuf::from(format!("/tmp/{}-{user}", profile.app_name("fcode"))).join("daemon.sock")
    }
    #[cfg(windows)]
    {
        let suffix = profile.dir_suffix();
        PathBuf::from(format!(r"\\.\pipe\fcode-daemon-v1{suffix}"))
    }
}

/// Serve the platform IPC listener until shutdown.
///
/// # Errors
///
/// Returns an I/O error when binding the socket or pipe fails.
pub async fn serve_listener(
    socket: &Path,
    state: DaemonState,
    shutdown: CancellationToken,
    forced: CancellationToken,
    ready: Option<tokio::sync::oneshot::Sender<Result<(), String>>>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if socket.exists() {
            let metadata = std::fs::symlink_metadata(socket)?;
            if !std::os::unix::fs::FileTypeExt::is_socket(&metadata.file_type()) {
                return Err(format!("{} exists and is not a socket", socket.display()).into());
            }
            let before_dev = std::os::unix::fs::MetadataExt::dev(&metadata);
            let before_ino = std::os::unix::fs::MetadataExt::ino(&metadata);
            match tokio::net::UnixStream::connect(socket).await {
                Ok(_) => {
                    return Err(format!(
                        "{} is already served by another daemon",
                        socket.display()
                    )
                    .into());
                }
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                    let current = std::fs::symlink_metadata(socket)?;
                    if !std::os::unix::fs::FileTypeExt::is_socket(&current.file_type())
                        || std::os::unix::fs::MetadataExt::dev(&current) != before_dev
                        || std::os::unix::fs::MetadataExt::ino(&current) != before_ino
                    {
                        return Err(format!("{} changed while checking", socket.display()).into());
                    }
                    std::fs::remove_file(socket)?;
                }
                Err(error) => return Err(error.into()),
            }
        }
        if let Some(parent) = socket.parent() {
            std::fs::create_dir_all(parent)?;
            if parent
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("fcode"))
            {
                std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        let listener = tokio::net::UnixListener::bind(socket)?;
        let bound_meta = std::fs::symlink_metadata(socket)?;
        let bound_dev = std::os::unix::fs::MetadataExt::dev(&bound_meta);
        let bound_ino = std::os::unix::fs::MetadataExt::ino(&bound_meta);
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
        if let Some(ready) = ready {
            let _ = ready.send(Ok(()));
        }
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (stream, _) = accepted?;
                    let state = state.clone();
                    let child = shutdown.child_token();
                    let daemon_shutdown = shutdown.clone();
                    let forced = forced.clone();
                    tokio::spawn(async move {
                        if let Err(error) = serve_connection(stream, state, child, daemon_shutdown, forced).await {
                            tracing::debug!(%error, "ipc connection ended");
                        }
                    });
                }
                () = shutdown.cancelled() => break,
            }
        }
        if let Ok(current) = std::fs::symlink_metadata(socket)
            && std::os::unix::fs::FileTypeExt::is_socket(&current.file_type())
            && std::os::unix::fs::MetadataExt::dev(&current) == bound_dev
            && std::os::unix::fs::MetadataExt::ino(&current) == bound_ino
        {
            let _ = std::fs::remove_file(socket);
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ServerOptions;
        let mut first = true;
        let mut ready = ready;
        loop {
            let server = ServerOptions::new()
                .first_pipe_instance(first)
                .create(socket)?;
            if first {
                if let Some(ready) = ready.take() {
                    let _ = ready.send(Ok(()));
                }
                first = false;
            }
            tokio::select! {
                connected = server.connect() => {
                    connected?;
                    let state = state.clone();
                    let child = shutdown.child_token();
                    let daemon_shutdown = shutdown.clone();
                    let forced = forced.clone();
                    tokio::spawn(async move {
                        if let Err(error) = serve_connection(server, state, child, daemon_shutdown, forced).await {
                            tracing::debug!(%error, "ipc connection ended");
                        }
                    });
                }
                () = shutdown.cancelled() => break,
            }
        }
        Ok(())
    }
}

/// Convenience wrapper for tests and tests that need the hello capability set.
#[must_use]
pub fn test_hello(client: ClientKind) -> ClientRequest {
    ClientRequest::Hello(fcode_protocol::HelloRequest {
        protocol_version: fcode_protocol::PROTOCOL_VERSION.to_string(),
        client,
    })
}
