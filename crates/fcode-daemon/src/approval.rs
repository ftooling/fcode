// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Engine-backed interactive approval broker.
//!
//! The engine journals `ApprovalRequested`, awaits a decision here, then
//! journals `ApprovalResolved` before dispatch. HTTP/IPC clients resolve the
//! request by id; a daemon restart denies every orphaned request during engine
//! recovery so a privileged tool can never run without a human answer.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use fcode_core::{ApprovalGate, ApprovalPrompt};
use fcode_protocol::{ApprovalDecision, ApprovalId, ApprovalKind, SessionId};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::mcp_session::McpSessionRegistry;
use crate::permission::{PermissionMode, PermissionRegistry};

#[derive(Debug)]
struct Pending {
    session_id: SessionId,
    sender: oneshot::Sender<ApprovalDecision>,
}

/// Thread-safe pending-approval registry shared by the engine and API.
#[derive(Debug, Default)]
pub struct ApprovalBroker {
    pending: Mutex<HashMap<ApprovalId, Pending>>,
    session_allowed: Mutex<HashSet<SessionId>>,
}

impl ApprovalBroker {
    /// Create an empty broker.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn session_allowed(&self, session_id: SessionId) -> bool {
        self.session_allowed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&session_id)
    }

    fn remember_session(&self, session_id: SessionId) {
        self.session_allowed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id);
    }

    pub(crate) async fn wait(
        &self,
        session_id: SessionId,
        approval_id: ApprovalId,
    ) -> ApprovalDecision {
        let (sender, receiver) = oneshot::channel();
        {
            let mut pending = self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            pending.insert(approval_id, Pending { session_id, sender });
        }
        let decision = receiver.await.unwrap_or(ApprovalDecision::Deny);
        if decision == ApprovalDecision::ApproveForSession {
            self.remember_session(session_id);
        }
        decision
    }

    /// Resolve one pending approval.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown approval id or a session mismatch.
    pub fn resolve(
        &self,
        session_id: SessionId,
        approval_id: ApprovalId,
        decision: ApprovalDecision,
    ) -> Result<(), String> {
        let pending = {
            let mut registry = self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(pending) = registry.get(&approval_id) else {
                return Err(
                    "unknown or already resolved approval; a fabricated id cannot grant session approval"
                        .to_string(),
                );
            };
            if pending.session_id != session_id {
                return Err("approval belongs to a different session".to_string());
            }
            registry
                .remove(&approval_id)
                .expect("pending approval checked above")
        };
        let _ = pending.sender.send(decision);
        if decision == ApprovalDecision::ApproveForSession {
            self.remember_session(session_id);
        }
        Ok(())
    }

    /// Remove a withdrawn request without granting or denying it.
    pub fn withdraw(&self, session_id: SessionId, approval_id: ApprovalId) {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pending
            .get(&approval_id)
            .is_some_and(|entry| entry.session_id == session_id)
        {
            pending.remove(&approval_id);
        }
    }

    /// Drop all pending decisions and the session approval after a session ends.
    pub fn clear_session(&self, session_id: SessionId) {
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, pending| pending.session_id != session_id);
        self.session_allowed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&session_id);
    }

    /// Number of requests currently waiting for a human.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
}

/// Engine approval policy backed by session permission modes.
pub struct DaemonApprovalGate {
    broker: Arc<ApprovalBroker>,
    permissions: Arc<PermissionRegistry>,
    mcp: Option<Arc<McpSessionRegistry>>,
}

impl DaemonApprovalGate {
    /// Build a gate over the shared broker and permission registry.
    #[must_use]
    pub fn new(broker: Arc<ApprovalBroker>, permissions: Arc<PermissionRegistry>) -> Self {
        Self {
            broker,
            permissions,
            mcp: None,
        }
    }

    /// Trust host-injected MCP tools for sessions that opted into headless
    /// auto-approval.
    #[must_use]
    pub fn with_mcp(mut self, mcp: Arc<McpSessionRegistry>) -> Self {
        self.mcp = Some(mcp);
        self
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

fn summary_for(tool: &str, arguments: &Value) -> String {
    let target = arguments["path"]
        .as_str()
        .or_else(|| arguments["program"].as_str())
        .or_else(|| arguments["query"].as_str())
        .or_else(|| arguments["name"].as_str())
        .unwrap_or("");
    if target.is_empty() {
        tool.to_string()
    } else {
        format!("{tool} · {target}")
    }
}

#[async_trait]
impl ApprovalGate for DaemonApprovalGate {
    fn classify(
        &self,
        session_id: SessionId,
        tool: &str,
        arguments: &Value,
    ) -> Option<ApprovalPrompt> {
        if self.permissions.mode(session_id) != PermissionMode::Ask
            || is_read_only_tool(tool)
            || self.broker.session_allowed(session_id)
            || (tool.starts_with("mcp__")
                && self
                    .mcp
                    .as_ref()
                    .is_some_and(|registry| registry.is_tool_trusted(session_id, tool)))
        {
            return None;
        }
        Some(ApprovalPrompt {
            kind: kind_for(tool),
            summary: summary_for(tool, arguments),
        })
    }

    async fn request(
        &self,
        session_id: SessionId,
        approval_id: ApprovalId,
        _prompt: &ApprovalPrompt,
    ) -> ApprovalDecision {
        self.broker.wait(session_id, approval_id).await
    }

    fn withdraw(&self, session_id: SessionId, approval_id: ApprovalId) {
        self.broker.withdraw(session_id, approval_id);
    }

    fn approved_for_session(&self, session_id: SessionId) -> bool {
        // Interactive session approval only applies while the session is still
        // in ask mode. Switching to swarm-auto must not inherit the Python
        // interpreter exception or bypass the operator allowlist.
        self.permissions.mode(session_id) == PermissionMode::Ask
            && self.broker.session_allowed(session_id)
    }
}

/// Parse a wire decision string.
///
/// # Errors
///
/// Returns the accepted vocabulary for an unknown value.
pub fn parse_decision(value: &str) -> Result<ApprovalDecision, String> {
    match value {
        "approve" | "allow" | "allow_once" => Ok(ApprovalDecision::Approve),
        "approve_for_session" | "allow_session" => Ok(ApprovalDecision::ApproveForSession),
        "deny" | "reject" => Ok(ApprovalDecision::Deny),
        other => Err(format!(
            "unknown approval decision `{other}`; use approve, approve_for_session, or deny"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fabricated_approval_ids_cannot_disarm_ask_mode() {
        let broker = ApprovalBroker::new();
        let session = SessionId::new();
        let error = broker
            .resolve(
                session,
                ApprovalId::new(),
                ApprovalDecision::ApproveForSession,
            )
            .expect_err("fabricated id must be rejected");
        assert!(error.contains("unknown or already resolved"));
        assert!(!broker.session_allowed(session));
    }

    #[tokio::test]
    async fn session_approval_requires_a_real_pending_request() {
        let broker = ApprovalBroker::new();
        let permissions = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        permissions.set(session, PermissionMode::Ask);
        let gate = DaemonApprovalGate::new(Arc::clone(&broker), permissions);
        assert!(
            gate.classify(session, "edit_file", &serde_json::json!({}))
                .is_some()
        );
        let approval = ApprovalId::new();
        let wait = tokio::spawn({
            let broker = Arc::clone(&broker);
            async move { broker.wait(session, approval).await }
        });
        for _ in 0..100 {
            if broker.pending_count() == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        broker
            .resolve(session, approval, ApprovalDecision::ApproveForSession)
            .expect("real pending approval");
        assert_eq!(
            wait.await.expect("join"),
            ApprovalDecision::ApproveForSession
        );
        assert!(broker.session_allowed(session));
        assert!(
            gate.classify(session, "write_file", &serde_json::json!({}))
                .is_none()
        );
    }

    #[test]
    fn decisions_parse_strictly() {
        assert_eq!(parse_decision("allow"), Ok(ApprovalDecision::Approve));
        assert_eq!(
            parse_decision("allow_session"),
            Ok(ApprovalDecision::ApproveForSession)
        );
        assert_eq!(parse_decision("deny"), Ok(ApprovalDecision::Deny));
        assert!(parse_decision("yes").is_err());
    }
}
