// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Newline-delimited JSON IPC frames shared by the daemon and its clients.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::MAX_FRAME_BYTES;
use crate::error::{ErrorCode, ProtocolError};
use crate::event::{ApprovalDecision, ApprovalKind, SessionEvent, validate_event_batch};
use crate::ids::{ApprovalId, SessionId, TurnId};
use crate::session::{SessionStatus, SessionSummary};

/// Default number of journal events returned by `GetEvents`.
pub const DEFAULT_EVENT_PAGE: u32 = 100;
/// Hard cap on `GetEvents` page size.
pub const MAX_EVENT_PAGE: u32 = 500;
/// Hard cap on `ListSessions` page size.
pub const MAX_SESSION_PAGE: u32 = 200;
/// Hard cap on a single prompt's UTF-8 byte length.
pub const MAX_PROMPT_BYTES: usize = 1024 * 1024;
/// Hard cap on a session title's UTF-8 byte length.
pub const MAX_TITLE_BYTES: usize = 4 * 1024;

/// Kind of client connected to the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    /// The Ratatui terminal client.
    Tui,
    /// The Tauri desktop shell.
    Desktop,
    /// An ACP editor bridge.
    Acp,
    /// An MCP server or client.
    Mcp,
    /// A headless CLI invocation.
    Cli,
    /// An integration test.
    Test,
}

/// Features the daemon advertises after the handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Capabilities {
    /// Streaming assistant deltas are available through
    /// [`ServerNotification::AssistantDelta`].
    pub streaming: bool,
    /// Approval cards can be resolved over IPC.
    pub approvals: bool,
    /// The daemon can serve ACP peers.
    pub acp: bool,
    /// The daemon exposes MCP tools.
    pub mcp: bool,
    /// The desktop bridge is available.
    pub desktop: bool,
}

/// First request on every connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HelloRequest {
    /// Protocol version the client implements.
    pub protocol_version: String,
    /// Client type, used for capability negotiation and logging.
    pub client: ClientKind,
}

/// Handshake result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HelloResponse {
    /// Protocol version the daemon implements.
    pub protocol_version: String,
    /// Daemon build version.
    pub daemon_version: String,
    /// Negotiated capabilities.
    pub capabilities: Capabilities,
}

/// Requests accepted by the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "method", content = "params")]
pub enum ClientRequest {
    /// Protocol handshake; must be the first request.
    Hello(HelloRequest),
    /// Create a new persisted session.
    StartSession {
        /// Working directory the session may edit.
        cwd: String,
        /// Provider/model pair, for example `openai/gpt-5.2`.
        model: String,
        /// Optional human-readable title.
        title: Option<String>,
        /// Optional first prompt to submit after creation.
        prompt: Option<String>,
    },
    /// Reopen an existing session.
    ResumeSession {
        /// Session to reopen.
        session_id: SessionId,
    },
    /// Submit a prompt to an idle session.
    SubmitPrompt {
        /// Target session.
        session_id: SessionId,
        /// Client-generated turn identifier for idempotent retries.
        turn_id: TurnId,
        /// Prompt text; capped by [`MAX_PROMPT_BYTES`].
        text: String,
    },
    /// List recent sessions, newest first.
    ListSessions {
        /// Optional page size, capped by [`MAX_SESSION_PAGE`].
        limit: Option<u32>,
    },
    /// Fetch a window of the session journal.
    GetEvents {
        /// Target session.
        session_id: SessionId,
        /// Return events with `seq` greater than this value.
        after_seq: Option<u64>,
        /// Optional page size, capped by [`MAX_EVENT_PAGE`].
        limit: Option<u32>,
    },
    /// Resolve a pending approval.
    ResolveApproval {
        /// Target session.
        session_id: SessionId,
        /// Approval from the matching `ApprovalRequested` event.
        approval_id: ApprovalId,
        /// Decision to apply.
        decision: ApprovalDecision,
    },
    /// Cancel the active turn.
    CancelTurn {
        /// Target session.
        session_id: SessionId,
        /// Turn to cancel.
        turn_id: TurnId,
    },
    /// Liveness probe.
    Ping {
        /// Opaque value echoed in `Pong`.
        nonce: Option<String>,
    },
    /// Ask the daemon to stop.
    Shutdown {
        /// Skip graceful drain when true.
        force: bool,
    },
}

fn invalid(message: impl Into<String>) -> ProtocolError {
    ProtocolError::new(ErrorCode::InvalidRequest, message)
}

fn validate_prompt(text: &str) -> Result<(), ProtocolError> {
    if text.is_empty() {
        return Err(invalid("prompt must not be empty"));
    }
    if text.len() > MAX_PROMPT_BYTES {
        return Err(invalid(format!(
            "prompt is {} bytes, limit is {MAX_PROMPT_BYTES}",
            text.len()
        )));
    }
    Ok(())
}

impl ClientRequest {
    /// Enforce byte limits and page caps before the daemon acts on a request.
    ///
    /// # Errors
    ///
    /// Returns an `invalid_request` protocol error when a limit is exceeded.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        match self {
            Self::Hello(hello) => {
                if hello.protocol_version.is_empty() {
                    return Err(invalid("protocol_version must not be empty"));
                }
            }
            Self::StartSession {
                cwd,
                model,
                title,
                prompt,
            } => {
                if cwd.is_empty() {
                    return Err(invalid("cwd must not be empty"));
                }
                if model.is_empty() {
                    return Err(invalid("model must not be empty"));
                }
                if let Some(title) = title
                    && title.len() > MAX_TITLE_BYTES
                {
                    return Err(invalid(format!(
                        "title is {} bytes, limit is {MAX_TITLE_BYTES}",
                        title.len()
                    )));
                }
                if let Some(prompt) = prompt {
                    validate_prompt(prompt)?;
                }
            }
            Self::SubmitPrompt { text, .. } => validate_prompt(text)?,
            Self::ListSessions { limit } => {
                if let Some(limit) = limit
                    && (*limit == 0 || *limit > MAX_SESSION_PAGE)
                {
                    return Err(invalid(format!(
                        "session page size must be between 1 and {MAX_SESSION_PAGE}"
                    )));
                }
            }
            Self::GetEvents { limit, .. } => {
                if let Some(limit) = limit
                    && (*limit == 0 || *limit > MAX_EVENT_PAGE)
                {
                    return Err(invalid(format!(
                        "event page size must be between 1 and {MAX_EVENT_PAGE}"
                    )));
                }
            }
            Self::ResumeSession { .. }
            | Self::ResolveApproval { .. }
            | Self::CancelTurn { .. }
            | Self::Ping { .. }
            | Self::Shutdown { .. } => {}
        }
        Ok(())
    }
}

/// Responses returned by the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "result", content = "data")]
pub enum ServerResponse {
    /// Handshake result.
    Hello(HelloResponse),
    /// A session was created or reopened.
    SessionStarted {
        /// Session identifier.
        session_id: SessionId,
        /// Turn created by an initial prompt, if any.
        turn_id: Option<TurnId>,
        /// Sequence number of the newest event.
        seq: u64,
    },
    /// Session list, newest first.
    Sessions {
        /// Session summaries.
        sessions: Vec<SessionSummary>,
    },
    /// A journal window.
    Events {
        /// Session the events belong to.
        session_id: SessionId,
        /// Events ordered by `seq`.
        events: Vec<SessionEvent>,
        /// Sequence number to pass as `after_seq` for the next page.
        next_seq: Option<u64>,
        /// Whether more events exist beyond this page.
        has_more: bool,
    },
    /// A request was accepted.
    Ack {
        /// Session affected, when applicable.
        session_id: Option<SessionId>,
        /// Newest sequence number after the operation.
        seq: Option<u64>,
    },
    /// Liveness reply.
    Pong {
        /// Echo of the request nonce.
        nonce: Option<String>,
    },
    /// The daemon is stopping.
    ShuttingDown,
    /// The request failed.
    Error(ProtocolError),
}

/// Unnumbered push messages from the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "notification", content = "data")]
pub enum ServerNotification {
    /// Incremental assistant text for an active turn.
    AssistantDelta {
        /// Session being updated.
        session_id: SessionId,
        /// Turn that produced the delta.
        turn_id: TurnId,
        /// Incremental text.
        text: String,
    },
    /// A privileged action is blocked on a human decision.
    ApprovalPending {
        /// Session waiting for the decision.
        session_id: SessionId,
        /// Approval to resolve.
        approval_id: ApprovalId,
        /// Capability class being requested.
        kind: ApprovalKind,
        /// Short summary safe to render in a card.
        summary: String,
    },
    /// The session lifecycle state changed.
    SessionStatusChanged {
        /// Session that changed.
        session_id: SessionId,
        /// New state.
        status: SessionStatus,
    },
}

/// One newline-delimited IPC frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "frame", content = "body")]
pub enum IpcFrame {
    /// Client-to-daemon request with a correlation identifier.
    Request {
        /// Correlates the matching response.
        request_id: u64,
        /// Request payload.
        request: ClientRequest,
    },
    /// Daemon-to-client response with the same correlation identifier.
    Response {
        /// Correlation identifier from the request.
        request_id: u64,
        /// Response payload.
        response: ServerResponse,
    },
    /// Unnumbered session event push.
    Event {
        /// Published session event.
        event: SessionEvent,
    },
    /// Unnumbered notification push.
    Notification {
        /// Published notification.
        notification: ServerNotification,
    },
}

/// Why a frame could not be encoded.
#[derive(Debug)]
pub enum FrameError {
    /// The payload could not be serialized.
    Serialize(serde_json::Error),
    /// The encoded frame (including the newline) exceeds [`MAX_FRAME_BYTES`].
    TooLarge {
        /// Encoded size including the trailing newline.
        size: usize,
        /// Hard limit.
        limit: usize,
    },
    /// The frame failed semantic validation.
    Invalid(ProtocolError),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Serialize(error) => write!(f, "frame serialization failed: {error}"),
            Self::TooLarge { size, limit } => {
                write!(f, "frame is {size} bytes, limit is {limit}")
            }
            Self::Invalid(error) => write!(f, "invalid frame: {error}"),
        }
    }
}

impl std::error::Error for FrameError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Serialize(error) => Some(error),
            Self::Invalid(error) => Some(error),
            Self::TooLarge { .. } => None,
        }
    }
}

impl From<serde_json::Error> for FrameError {
    fn from(error: serde_json::Error) -> Self {
        Self::Serialize(error)
    }
}

impl IpcFrame {
    /// Validate semantic limits before encoding.
    ///
    /// # Errors
    ///
    /// Returns [`FrameError::Invalid`] when a request exceeds a documented
    /// limit or an event has an invalid sequence.
    pub fn validate(&self) -> Result<(), FrameError> {
        match self {
            Self::Request { request, .. } => request.validate().map_err(FrameError::Invalid),
            Self::Event { event } => {
                validate_event_batch(event.session_id, std::slice::from_ref(event))
                    .map_err(|message| FrameError::Invalid(invalid(message)))
            }
            Self::Response { response, .. } => {
                if let ServerResponse::Events {
                    session_id, events, ..
                } = response
                    && !events.is_empty()
                {
                    validate_event_batch(*session_id, events)
                        .map_err(|message| FrameError::Invalid(invalid(message)))?;
                }
                Ok(())
            }
            Self::Notification { .. } => Ok(()),
        }
    }

    /// Encode the frame as one newline-terminated JSON object.
    ///
    /// # Errors
    ///
    /// Returns [`FrameError::Invalid`] for an out-of-bounds request and
    /// [`FrameError::TooLarge`] rather than emitting an oversized frame.
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        self.validate()?;
        let mut bytes = serde_json::to_vec(self)?;
        let size = bytes.len() + 1;
        if size > MAX_FRAME_BYTES {
            return Err(FrameError::TooLarge {
                size,
                limit: MAX_FRAME_BYTES,
            });
        }
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// Whether the encoded frame fits in the IPC frame limit.
    ///
    /// # Errors
    ///
    /// Returns a serialization or validation error; a size overflow is
    /// reported as `Ok(false)`, not as an error.
    pub fn fits_in_frame(&self) -> Result<bool, FrameError> {
        match self.encode() {
            Ok(_) => Ok(true),
            Err(FrameError::TooLarge { .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
