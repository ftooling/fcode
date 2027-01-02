// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Projection of journal events into searchable text.

use fcode_protocol::{SessionEvent, SessionEventKind};

/// Maximum searchable text retained per event (64 KiB).
pub const MAX_SEARCH_TEXT: usize = 64 * 1024;

/// Build the FTS5 text for one event.
#[must_use]
pub fn searchable_text(event: &SessionEvent) -> String {
    let text = match &event.kind {
        SessionEventKind::SessionStarted { cwd, model, title } => {
            format!("{title} {cwd} {model}")
        }
        SessionEventKind::SessionResumed { .. } => String::new(),
        SessionEventKind::SessionRenamed { title, .. } => title.clone(),
        SessionEventKind::SessionBranched { parent } => format!("branched from {parent}"),
        SessionEventKind::ModelChanged { from, to } => format!("model {from} -> {to}"),
        SessionEventKind::UserMessage { text, .. } => text.clone(),
        SessionEventKind::AssistantDelta { text, .. } => text.clone(),
        SessionEventKind::AssistantMessage {
            text, reasoning, ..
        } => format!("{text}\n{}", reasoning.as_deref().unwrap_or_default()),
        SessionEventKind::ToolCallRequested {
            tool, arguments, ..
        } => format!("{tool} {arguments}"),
        SessionEventKind::ToolCallCompleted { output, .. } => output.clone(),
        SessionEventKind::StepCompleted { model, .. } => format!("step {model}"),
        SessionEventKind::ProviderRetry {
            attempt,
            max_attempts,
            reason,
            ..
        } => format!("retry {attempt}/{max_attempts}: {reason}"),
        SessionEventKind::ApprovalRequested { summary, .. } => summary.clone(),
        SessionEventKind::ApprovalResolved { decision, .. } => format!("{decision:?}"),
        SessionEventKind::TurnCancelled { reason, .. } => reason.clone(),
        SessionEventKind::TurnPaused { step_limit, .. } => {
            format!("paused at step limit {step_limit}")
        }
        SessionEventKind::VerificationCompleted { status, checks, .. } => {
            let mut text = format!("verification {}", status.as_str());
            for check in checks {
                text.push(' ');
                text.push_str(&check.name);
                if let Some(exit_code) = check.exit_code {
                    text.push_str(&format!(" exit {exit_code}"));
                }
                if !check.output.is_empty() {
                    text.push(' ');
                    text.push_str(&check.output);
                }
            }
            text
        }
        SessionEventKind::Notice { text } => text.clone(),
        SessionEventKind::Error { error } => error.message.clone(),
        SessionEventKind::SessionEnded { reason } => format!("{reason:?}"),
    };
    truncate_chars(&text, MAX_SEARCH_TEXT)
}

/// Quote every whitespace-separated term so FTS5 treats it literally.
#[must_use]
pub fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .filter(|term| !term.is_empty())
        .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    value.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fcode_protocol::{SessionId, TurnId};

    fn event(kind: SessionEventKind) -> SessionEvent {
        SessionEvent::new(SessionId::new(), 1, kind)
    }

    #[test]
    fn every_event_kind_produces_searchable_text() {
        let events = [
            event(SessionEventKind::SessionStarted {
                cwd: "/repo".to_string(),
                model: "mock-provider/model".to_string(),
                title: "Fix the bug".to_string(),
            }),
            event(SessionEventKind::UserMessage {
                turn_id: TurnId::new(),
                text: "find the memory leak".to_string(),
            }),
            event(SessionEventKind::AssistantMessage {
                turn_id: TurnId::new(),
                text: "use the profiler".to_string(),
                reasoning: Some("the heap grows".to_string()),
                model: "mock-provider/model".to_string(),
                usage: None,
            }),
            event(SessionEventKind::ToolCallRequested {
                turn_id: TurnId::new(),
                call_id: fcode_protocol::ToolCallId::new(),
                provider_call_id: None,
                reasoning: None,
                thought_signature: None,
                tool: "search".to_string(),
                arguments: serde_json::json!({"q": "leak"}),
            }),
            event(SessionEventKind::StepCompleted {
                turn_id: TurnId::new(),
                step: 1,
                model: "mock-provider/model".to_string(),
                usage: fcode_protocol::TokenUsage::default(),
                tool_calls: 1,
                duration_ms: 5,
                attempts: 1,
            }),
            event(SessionEventKind::ToolCallCompleted {
                turn_id: TurnId::new(),
                call_id: fcode_protocol::ToolCallId::new(),
                ok: true,
                output: "no leaks found".to_string(),
                duration_ms: 3,
                reason: None,
                timeout_ms: None,
            }),
            event(SessionEventKind::SessionEnded {
                reason: fcode_protocol::EndReason::Completed,
            }),
        ];
        for event in events {
            assert!(
                !searchable_text(&event).is_empty(),
                "empty text for {}",
                event.id
            );
        }
    }

    #[test]
    fn searchable_text_is_capped_on_a_char_boundary() {
        let text = "é".repeat(MAX_SEARCH_TEXT + 10);
        let event = event(SessionEventKind::UserMessage {
            turn_id: TurnId::new(),
            text,
        });
        let projected = searchable_text(&event);
        assert_eq!(projected.chars().count(), MAX_SEARCH_TEXT);
        assert!(projected.chars().all(|ch| ch == 'é'));
    }

    #[test]
    fn fts_query_quotes_terms_and_rejects_empty_input() {
        assert_eq!(
            fts_query("  memory  leak "),
            Some("\"memory\" \"leak\"".to_string())
        );
        assert_eq!(fts_query("a\"b"), Some("\"a\"\"b\"".to_string()));
        assert_eq!(fts_query("   "), None);
    }
}
