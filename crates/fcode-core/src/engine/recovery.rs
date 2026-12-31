// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Crash recovery for stale sessions and unclosed approvals.

use super::*;

impl SessionEngine {
    /// Close approvals that were pending when the daemon stopped.
    ///
    /// The interrupted tool never dispatched, so a durable `Deny` is the only
    /// truthful recovery: it prevents a restarted daemon from silently running
    /// a privileged call that a human never approved.
    fn reconcile_approvals(&self) -> Result<usize, CoreError> {
        let sessions = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.list_sessions(u32::MAX)?
        };
        let mut resolved = 0;
        for summary in sessions {
            let _transition = self
                .inner
                .transition
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut projected = {
                let store = self
                    .inner
                    .store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                store.session(summary.id)?
            };
            if projected.status.is_terminal() {
                continue;
            }
            let mut open = std::collections::BTreeSet::new();
            let mut after = 0u64;
            loop {
                let page = {
                    let store = self
                        .inner
                        .store
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    store.load_events(summary.id, after, fcode_protocol::MAX_EVENT_PAGE)?
                };
                if page.is_empty() {
                    break;
                }
                after = page.last().map_or(after, |event| event.seq);
                for event in page {
                    match event.kind {
                        SessionEventKind::ApprovalRequested { approval_id, .. } => {
                            open.insert(approval_id);
                        }
                        SessionEventKind::ApprovalResolved { approval_id, .. } => {
                            open.remove(&approval_id);
                        }
                        _ => {}
                    }
                }
            }
            if open.is_empty() {
                continue;
            }
            let mut events = Vec::new();
            for approval_id in open {
                events.push(next_event(
                    &mut projected,
                    SessionEventKind::ApprovalResolved {
                        approval_id,
                        decision: ApprovalDecision::Deny,
                    },
                )?);
            }
            projected.status = SessionStatus::Idle;
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.append_events_and_summary(&events, &projected)?;
            resolved += events.len();
        }
        Ok(resolved)
    }

    /// Reconcile all unmatched claims once during exclusive startup recovery.
    fn reconcile_orphans(&self) -> Result<usize, CoreError> {
        let sessions = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.list_sessions(u32::MAX)?
        };
        let mut reconciled = 0;
        for summary in sessions {
            reconciled += self.reconcile_session_orphans(summary.id)?;
        }
        Ok(reconciled)
    }

    fn reconcile_session_orphans(&self, session_id: SessionId) -> Result<usize, CoreError> {
        let _transition = self
            .inner
            .transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let reconciled = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let claims = pending_claims(&store, session_id)?;
            if claims.is_empty() {
                return Ok(0);
            }
            let mut projected = store.session(session_id)?;
            if projected.status.is_terminal() {
                return Ok(0);
            }
            let reconciled = claims.len();
            let mut events = Vec::new();
            for claim in &claims {
                let event = next_event(
                    &mut projected,
                    SessionEventKind::ToolCallCompleted {
                        turn_id: claim.turn_id,
                        call_id: claim.call_id,
                        ok: false,
                        output: "indeterminate: interrupted tool call recovered after daemon restart; side effects were not re-executed".to_string(),
                        duration_ms: 0,
                        reason: None,
                        timeout_ms: None,
                    },
                )?;
                events.push(event);
            }
            store.append_events_and_summary(&events, &projected)?;
            reconciled
        };
        // Startup recovery runs before the engine is exposed; there are no
        // subscribers and no need to materialize per-event summaries.
        Ok(reconciled)
    }

    pub(super) fn recover(&self) -> Result<(), CoreError> {
        let sessions = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            // Recovery is not paginated by the IPC page cap.
            store.list_sessions(u32::MAX)?
        };
        for mut summary in sessions {
            if !matches!(
                summary.status,
                SessionStatus::Active | SessionStatus::AwaitingApproval
            ) {
                continue;
            }
            let last_kind = {
                let store = self
                    .inner
                    .store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                store.latest_event(summary.id)?.map(|event| event.kind)
            };
            if let Some(SessionEventKind::SessionEnded { .. }) = last_kind {
                summary.status = SessionStatus::Ended;
                let store = self
                    .inner
                    .store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                store.upsert_session(&summary)?;
                continue;
            }
            let from_seq = summary.last_seq;
            summary.status = SessionStatus::Idle;
            let update = {
                let store = self
                    .inner
                    .store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let event = append_locked(
                    &store,
                    &mut summary,
                    SessionEventKind::SessionResumed { from_seq },
                )?;
                JournalUpdate {
                    event,
                    summary: summary.clone(),
                }
            };
            self.publish_event(update)?;
        }
        self.reconcile_approvals()?;
        self.reconcile_orphans()?;
        Ok(())
    }
}
