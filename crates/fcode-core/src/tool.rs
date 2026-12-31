// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Write-ahead tool claims and orphan reconciliation.

use async_trait::async_trait;
use fcode_protocol::{
    ApprovalDecision, ApprovalId, ApprovalKind, SessionId, ToolCallId, TurnId,
    VerificationCheckResult, VerificationCheckSpec,
};
use serde_json::Value;
use std::time::Duration;

use crate::error::CoreError;

/// Default maximum runtime for one tool invocation when the dispatcher does
/// not override the limit.
pub const DEFAULT_TOOL_TIMEOUT: Duration = Duration::from_secs(300);

/// One persisted tool-call claim.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolClaim {
    /// Session owning the turn.
    pub session_id: SessionId,
    /// Turn that requested the call.
    pub turn_id: TurnId,
    /// Claim identifier.
    pub call_id: ToolCallId,
    /// Registered tool name.
    pub tool: String,
    /// Validated JSON arguments.
    pub arguments: Value,
}

/// One tool invocation handed to a dispatcher.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolInvocation {
    /// Session owning the turn.
    pub session_id: SessionId,
    /// Canonical workspace authorized for this invocation.
    pub cwd: std::path::PathBuf,
    /// Effective repository bound when the invocation was claimed, before any
    /// approval wait. `None` keeps the legacy registry lookup for direct
    /// dispatcher callers.
    pub bound_cwd: Option<std::path::PathBuf>,
    /// Turn that requested the call.
    pub turn_id: TurnId,
    /// Claim identifier.
    pub call_id: ToolCallId,
    /// Registered tool name.
    pub tool: String,
    /// Validated JSON arguments.
    pub arguments: Value,
    /// Whether the user explicitly approved this invocation in the current
    /// session (one-time or for the session). Policy-gated interactive
    /// interpreters require this signal; it never widens the default allowlist.
    pub approved_by_user: bool,
}

/// One capability that needs a human decision before dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalPrompt {
    /// Capability class.
    pub kind: ApprovalKind,
    /// Short summary rendered in the approval card.
    pub summary: String,
}

/// Human approval boundary for privileged tool calls.
///
/// The engine journals `ApprovalRequested`, sets the session to
/// `awaiting_approval`, awaits the decision, and always journals
/// `ApprovalResolved` before dispatching (or refusing) the tool. Mode policy
/// lives in the implementation so the core crate stays transport-agnostic.
#[async_trait]
pub trait ApprovalGate: Send + Sync + 'static {
    /// Return a prompt when this call needs a human decision.
    fn classify(
        &self,
        session_id: SessionId,
        tool: &str,
        arguments: &Value,
    ) -> Option<ApprovalPrompt>;

    /// Await the user's decision for a journaled approval id.
    async fn request(
        &self,
        session_id: SessionId,
        approval_id: ApprovalId,
        prompt: &ApprovalPrompt,
    ) -> ApprovalDecision;

    /// Withdraw a request that was cancelled before a human decided.
    ///
    /// Implementations must not treat this as an approval or denial; the
    /// engine journals the denial itself.
    fn withdraw(&self, _session_id: SessionId, _approval_id: ApprovalId) {}

    /// Whether the user granted blanket session approval to this session.
    ///
    /// Used only to propagate the existing approval decision into the
    /// dispatcher. Defaults to false so test gates and read-only clients never
    /// approve implicitly.
    fn approved_for_session(&self, _session_id: SessionId) -> bool {
        false
    }
}

/// Executes a claimed tool.
#[async_trait]
pub trait ToolDispatcher: Send + Sync + 'static {
    /// Resolve the effective repository for a claimed invocation before any
    /// approval wait. The engine stores this in [`ToolInvocation::bound_cwd`]
    /// so repository switches during approval cannot redirect the call.
    ///
    /// # Errors
    ///
    /// Returns an error when the selected repository cannot be validated.
    async fn bind_invocation_cwd(
        &self,
        _session_id: SessionId,
        cwd: &std::path::Path,
    ) -> Result<std::path::PathBuf, CoreError> {
        Ok(cwd.to_path_buf())
    }

    /// Maximum runtime the engine allows for this invocation.
    ///
    /// Returning `None` disables the engine deadline. The default keeps every
    /// tool call bounded at [`DEFAULT_TOOL_TIMEOUT`] even when a dispatcher only
    /// implements [`Self::dispatch`]; dispatchers can override per tool.
    fn timeout(&self, _invocation: &ToolInvocation) -> Option<Duration> {
        Some(DEFAULT_TOOL_TIMEOUT)
    }

    /// Run one tool and return its bounded output.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] on failure. The engine still journals a failed
    /// `ToolCallCompleted` before surfacing the error.
    async fn dispatch(&self, invocation: ToolInvocation) -> Result<String, CoreError>;

    /// Run one configured verification check inside the workspace sandbox.
    ///
    /// The default fails closed so a dispatcher that cannot run workspace
    /// checks reports a failed check instead of pretending verification passed.
    async fn verify_check(
        &self,
        _session_id: SessionId,
        _cwd: &std::path::Path,
        _session_workspace_root: &std::path::Path,
        spec: &VerificationCheckSpec,
    ) -> Result<VerificationCheckResult, CoreError> {
        Err(CoreError::Backend(format!(
            "verification checks are not supported by this dispatcher: {}",
            spec.program
        )))
    }
}
