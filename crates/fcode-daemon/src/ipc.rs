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
                options: fcode_core::SessionOptions {
                    workspace_instructions: state.default_workspace_instructions(),
                    ..fcode_core::SessionOptions::default()
                },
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
                    Ok(mut ticket) => {
                        if let Some(working_dir) = state.session_instruction_working_dir(session_id)
                        {
                            ticket.set_instruction_working_dir(working_dir);
                        }
                        let prompt_turn_id = ticket.turn_id();
                        // Hook dispatch and turn execution run in the daemon
                        // task, in order, so the connection loop keeps
                        // answering `CancelTurn`, `Ping`, and shutdown while a
                        // slow `prompt_sent` hook executes.
                        let hook_state = state.clone();
                        let engine = Arc::clone(&state.engine);
                        tokio::spawn(async move {
                            let _ = crate::hooks::dispatch_prompt_sent_for_session(
                                &hook_state,
                                session_id,
                                prompt_turn_id,
                                &text,
                                0,
                            )
                            .await;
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
                Ok(sessions) => ServerResponse::Sessions {
                    sessions: sessions
                        .iter()
                        .map(fcode_protocol::SessionSummary::compact_for_list)
                        .collect(),
                },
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use fcode_core::{CoreError, ModelBackend, ModelReply, ModelRequest, ModelStep, SessionEngine};
    use fcode_protocol::{HelloRequest, PROTOCOL_VERSION};
    use tokio::net::UnixStream;

    struct DummyBackend;

    #[async_trait]
    impl ModelBackend for DummyBackend {
        async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
            Ok(ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                attempts: 1,
            })
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, CoreError> {
            Ok(ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
                attempts: 1,
            })
        }
    }

    struct CountingBackend {
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait]
    impl ModelBackend for CountingBackend {
        async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                attempts: 1,
            })
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, CoreError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
                attempts: 1,
            })
        }
    }

    /// Register a `hooks-demo` plugin whose `session_start` and `prompt_sent`
    /// hooks persist marker files inside the session workspace (the only
    /// directory the OS sandbox lets a hook write to).
    fn install_hook_plugin(state: &DaemonState, workspace: &std::path::Path) {
        let manifest_text = format!(
            r#"name = "hooks-demo"
version = "1.0.0"
description = "lifecycle hook demo"
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "session-start"
event = "session_start"
action = "warn"
executable = "sh"
args = ["-c", "printf %s \"$FCODE_HOOK_EVENT\" > {start_marker}"]
timeout_ms = 5000

[[hooks]]
name = "prompt-sent"
event = "prompt_sent"
action = "warn"
executable = "sh"
args = ["-c", "printf %s \"$FCODE_HOOK_EVENT\" > {prompt_marker}"]
timeout_ms = 5000
"#,
            start_marker = workspace.join("session_start.marker").display(),
            prompt_marker = workspace.join("prompt_sent.marker").display(),
        );
        let manifest = fcode_plugin::parse_manifest(&manifest_text).expect("hook manifest");
        let mut runtime = state.plugins.write().expect("plugins lock");
        runtime.register(manifest, PathBuf::from("/plugins/hooks-demo"), "test", true);
        runtime.start_all().expect("start hook plugin");
    }

    async fn read_frame(stream: &mut BufReader<tokio::net::unix::OwnedReadHalf>) -> IpcFrame {
        let mut line = String::new();
        let n = stream.read_line(&mut line).await.expect("read");
        assert!(n > 0, "unexpected eof");
        serde_json::from_str(line.trim_end()).expect("frame json")
    }

    async fn write_frame(stream: &mut tokio::net::unix::OwnedWriteHalf, frame: &IpcFrame) {
        let mut line = serde_json::to_string(frame).expect("json");
        line.push('\n');
        stream.write_all(line.as_bytes()).await.expect("write");
        stream.flush().await.expect("flush");
    }

    async fn hello(
        reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>,
        writer: &mut tokio::net::unix::OwnedWriteHalf,
    ) {
        let hello = IpcFrame::Request {
            request_id: 1,
            request: ClientRequest::Hello(HelloRequest {
                protocol_version: PROTOCOL_VERSION.to_string(),
                client: ClientKind::Cli,
            }),
        };
        write_frame(writer, &hello).await;
        let frame = read_frame(reader).await;
        match frame {
            IpcFrame::Response {
                response: ServerResponse::Hello(_),
                ..
            } => {}
            other => panic!("expected hello response, got {other:?}"),
        }
    }

    fn spawn_server(
        server: UnixStream,
        state: DaemonState,
        shutdown: &CancellationToken,
        forced: &CancellationToken,
    ) -> tokio::task::JoinHandle<()> {
        let request_shutdown = shutdown.clone();
        let daemon_shutdown = shutdown.clone();
        let forced_shutdown = forced.clone();
        tokio::spawn(async move {
            let result = serve_connection(
                server,
                state,
                request_shutdown,
                daemon_shutdown,
                forced_shutdown,
            )
            .await;
            if let Err(error) = result {
                // The client may disconnect while the daemon is shutting
                // down; a broken pipe on teardown is not a test failure.
                if error.kind() != std::io::ErrorKind::BrokenPipe {
                    panic!("serve_connection failed: {error}");
                }
            }
        })
    }

    async fn poll_marker(path: &std::path::Path) -> Option<String> {
        for _ in 0..50 {
            if let Ok(contents) = std::fs::read_to_string(path) {
                return Some(contents);
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        None
    }

    #[tokio::test]
    async fn start_session_dispatches_session_start_hook() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let state = DaemonState::new(engine);
        install_hook_plugin(&state, workspace.path());

        let (client, server) = UnixStream::pair().expect("pair");
        let shutdown = CancellationToken::new();
        let forced = CancellationToken::new();
        let handle = spawn_server(server, state, &shutdown, &forced);

        let (read_half, mut write_half) = client.into_split();
        let mut reader = BufReader::new(read_half);
        hello(&mut reader, &mut write_half).await;

        let start = IpcFrame::Request {
            request_id: 2,
            request: ClientRequest::StartSession {
                cwd: workspace.path().to_string_lossy().to_string(),
                model: "mock-provider/model".to_string(),
                title: Some("ipc-hook".to_string()),
                prompt: None,
            },
        };
        write_frame(&mut write_half, &start).await;
        let frame = read_frame(&mut reader).await;
        match frame {
            IpcFrame::Response {
                response: ServerResponse::SessionStarted { .. },
                ..
            } => {}
            other => panic!("expected SessionStarted, got {other:?}"),
        }

        // The daemon dispatches session_start inline, before replying, so the
        // marker is expected already; the short poll keeps the read forgiving.
        let seen = poll_marker(&workspace.path().join("session_start.marker")).await;
        assert_eq!(
            seen.as_deref(),
            Some("session_start"),
            "expected session_start hook marker to be written"
        );

        shutdown.cancel();
        drop(write_half);
        let _ = handle.await;
    }

    #[tokio::test]
    async fn submit_prompt_dispatches_prompt_sent_hook() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let state = DaemonState::new(engine);
        install_hook_plugin(&state, workspace.path());

        let (client, server) = UnixStream::pair().expect("pair");
        let shutdown = CancellationToken::new();
        let forced = CancellationToken::new();
        let handle = spawn_server(server, state, &shutdown, &forced);

        let (read_half, mut write_half) = client.into_split();
        let mut reader = BufReader::new(read_half);
        hello(&mut reader, &mut write_half).await;

        write_frame(
            &mut write_half,
            &IpcFrame::Request {
                request_id: 2,
                request: ClientRequest::StartSession {
                    cwd: workspace.path().to_string_lossy().to_string(),
                    model: "mock-provider/model".to_string(),
                    title: Some("ipc-hook".to_string()),
                    prompt: None,
                },
            },
        )
        .await;
        let session_id = match read_frame(&mut reader).await {
            IpcFrame::Response {
                response: ServerResponse::SessionStarted { session_id, .. },
                ..
            } => session_id,
            other => panic!("expected SessionStarted, got {other:?}"),
        };

        write_frame(
            &mut write_half,
            &IpcFrame::Request {
                request_id: 3,
                request: ClientRequest::SubmitPrompt {
                    session_id,
                    turn_id: fcode_protocol::TurnId::new(),
                    text: "hello hook".to_string(),
                },
            },
        )
        .await;
        // The daemon interleaves journal event frames with responses, so the
        // next frames may carry session traffic before the Ack arrives.
        match read_response(&mut reader, std::time::Duration::from_secs(5)).await {
            ServerResponse::Ack { .. } => {}
            other => panic!("expected Ack, got {other:?}"),
        }

        let seen = poll_marker(&workspace.path().join("prompt_sent.marker")).await;
        assert_eq!(
            seen.as_deref(),
            Some("prompt_sent"),
            "expected prompt_sent hook marker to be written"
        );

        shutdown.cancel();
        drop(write_half);
        let _ = handle.await;
    }

    /// Register a `hooks-demo` plugin whose `prompt_sent` hook announces it
    /// started and then blocks until a release file appears.
    fn install_slow_prompt_plugin(state: &DaemonState, workspace: &std::path::Path) {
        let script = format!(
            "printf %s started > {started}; while [ ! -e {release} ]; do sleep 0.05; done",
            started = workspace.join("hook_started").display(),
            release = workspace.join("release").display(),
        );
        let manifest_text = format!(
            r#"name = "hooks-demo"
version = "1.0.0"
description = "slow lifecycle hook demo"
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "prompt-sent"
event = "prompt_sent"
action = "observe"
executable = "sh"
args = ["-c", {script:?}]
timeout_ms = 15000
"#
        );
        let manifest = fcode_plugin::parse_manifest(&manifest_text).expect("slow hook manifest");
        let mut runtime = state.plugins.write().expect("plugins lock");
        runtime.register(manifest, PathBuf::from("/plugins/hooks-demo"), "test", true);
        runtime.start_all().expect("start hook plugin");
    }

    /// Read frames until a response arrives, skipping event traffic, and fail
    /// the test when the connection stays silent for too long.
    async fn read_response(
        reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>,
        within: std::time::Duration,
    ) -> ServerResponse {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !remaining.is_zero(),
                "no response frame within {within:?} of the request"
            );
            let frame = tokio::time::timeout(remaining, read_frame(reader))
                .await
                .unwrap_or_else(|_| panic!("no response frame within {within:?}"));
            if let IpcFrame::Response { response, .. } = frame {
                return response;
            }
        }
    }

    #[tokio::test]
    async fn slow_prompt_hooks_do_not_stall_ipc_cancellation_and_ping() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let engine = SessionEngine::open(
            dir.path().join("engine.sqlite3"),
            Arc::new(CountingBackend {
                calls: Arc::clone(&calls),
            }),
        )
        .expect("open engine");
        let state = DaemonState::new(engine);
        install_slow_prompt_plugin(&state, workspace.path());

        let (client, server) = UnixStream::pair().expect("pair");
        let shutdown = CancellationToken::new();
        let forced = CancellationToken::new();
        let server_state = state.clone();
        let handle = spawn_server(server, server_state, &shutdown, &forced);

        let (read_half, mut write_half) = client.into_split();
        let mut reader = BufReader::new(read_half);
        hello(&mut reader, &mut write_half).await;

        write_frame(
            &mut write_half,
            &IpcFrame::Request {
                request_id: 2,
                request: ClientRequest::StartSession {
                    cwd: workspace.path().to_string_lossy().to_string(),
                    model: "mock-provider/model".to_string(),
                    title: Some("ipc-slow-hook".to_string()),
                    prompt: None,
                },
            },
        )
        .await;
        match read_response(&mut reader, std::time::Duration::from_secs(2)).await {
            ServerResponse::SessionStarted { session_id, .. } => {
                let turn_id = fcode_protocol::TurnId::new();
                write_frame(
                    &mut write_half,
                    &IpcFrame::Request {
                        request_id: 3,
                        request: ClientRequest::SubmitPrompt {
                            session_id,
                            turn_id,
                            text: "hello slow hook".to_string(),
                        },
                    },
                )
                .await;

                // The acknowledgement must not wait for the hook: dispatch and
                // the turn run in the daemon task.
                match read_response(&mut reader, std::time::Duration::from_secs(2)).await {
                    ServerResponse::Ack { .. } => {}
                    other => panic!("expected Ack, got {other:?}"),
                }

                // Wait until the hook process is actually running.
                let started = workspace.path().join("hook_started");
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
                while !started.exists() {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "slow prompt hook did not start"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }

                // While the hook is still running, the connection must answer
                // control frames. Before the fix the read loop was parked in
                // `handle_request` until the hook finished.
                write_frame(
                    &mut write_half,
                    &IpcFrame::Request {
                        request_id: 4,
                        request: ClientRequest::Ping {
                            nonce: Some("42".to_string()),
                        },
                    },
                )
                .await;
                match read_response(&mut reader, std::time::Duration::from_secs(2)).await {
                    ServerResponse::Pong { nonce } => {
                        assert_eq!(nonce.as_deref(), Some("42"));
                    }
                    other => panic!("expected Pong, got {other:?}"),
                }
                write_frame(
                    &mut write_half,
                    &IpcFrame::Request {
                        request_id: 5,
                        request: ClientRequest::CancelTurn {
                            session_id,
                            turn_id,
                        },
                    },
                )
                .await;
                match read_response(&mut reader, std::time::Duration::from_secs(2)).await {
                    ServerResponse::Ack { seq, .. } => {
                        assert!(seq.is_some(), "cancellation must reach the turn")
                    }
                    other => panic!("expected cancel Ack, got {other:?}"),
                }

                // Release the hook; the already-cancelled turn must finish
                // without ever reaching the model backend.
                std::fs::write(workspace.path().join("release"), b"go").expect("release hook");
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
                loop {
                    let events = state
                        .engine
                        .events(session_id, 0, 1024)
                        .expect("journal events");
                    if events.iter().any(|event| {
                        matches!(
                            &event.kind,
                            fcode_protocol::SessionEventKind::TurnCancelled { turn_id: cancelled, .. }
                                if *cancelled == turn_id
                        )
                    }) {
                        break;
                    }
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "turn never completed after the hook released"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                assert_eq!(
                    calls.load(std::sync::atomic::Ordering::SeqCst),
                    0,
                    "a cancelled turn must not reach the model backend"
                );
            }
            other => panic!("expected SessionStarted, got {other:?}"),
        }

        shutdown.cancel();
        drop(write_half);
        let _ = handle.await;
    }
}
