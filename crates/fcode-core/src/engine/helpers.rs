// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Journal, locking, and path normalization helpers.

use super::*;

pub(super) fn canonical_db_path(path: &Path) -> Result<PathBuf, CoreError> {
    if path.exists() {
        return std::fs::canonicalize(path)
            .or_else(|_| std::path::absolute(path))
            .map_err(|error| CoreError::Workspace(format!("journal path: {error}")));
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = std::fs::canonicalize(parent)
        .or_else(|_| std::path::absolute(parent))
        .map_err(|error| CoreError::Workspace(format!("journal parent: {error}")))?;
    let name = path
        .file_name()
        .ok_or_else(|| CoreError::Workspace("journal path has no file name".into()))?;
    Ok(parent.join(name))
}

pub(super) fn acquire_writer_lock(path: &Path) -> Result<File, CoreError> {
    let mut lock_name = path.as_os_str().to_os_string();
    lock_name.push(".lock");
    let lock_path = PathBuf::from(lock_name);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|error| CoreError::Workspace(format!("journal lock: {error}")))?;
    file.try_lock_exclusive().map_err(|_| {
        CoreError::Workspace(format!(
            "journal {} is already owned by another engine",
            path.display()
        ))
    })?;
    Ok(file)
}

pub(super) fn next_event(
    summary: &mut SessionSummary,
    kind: SessionEventKind,
) -> Result<SessionEvent, CoreError> {
    let seq = summary.last_seq.saturating_add(1);
    let event = SessionEvent::new(summary.id, seq, kind);
    let fits =
        event_fits_in_frame(&event).map_err(|error| CoreError::EventTooLarge(error.to_string()))?;
    if !fits {
        return Err(CoreError::EventTooLarge(format!(
            "event seq {seq} exceeds the IPC frame limit"
        )));
    }
    summary.last_seq = seq;
    summary.event_count = summary.event_count.saturating_add(1);
    summary.updated_at = Timestamp::now();
    Ok(event)
}

pub(super) fn append_locked(
    store: &MemoryStore,
    summary: &mut SessionSummary,
    kind: SessionEventKind,
) -> Result<SessionEvent, CoreError> {
    let event = next_event(summary, kind)?;
    store.append_event_and_summary(&event, summary)?;
    Ok(event)
}

pub(super) fn turn_exists(
    store: &MemoryStore,
    session_id: SessionId,
    turn_id: TurnId,
) -> Result<bool, CoreError> {
    let mut after = 0;
    loop {
        let page = store.load_events(session_id, after, fcode_protocol::MAX_EVENT_PAGE)?;
        if page.is_empty() {
            break;
        }
        after = page.last().map_or(after, |event| event.seq);
        for event in page {
            if let SessionEventKind::UserMessage { turn_id: seen, .. } = event.kind
                && seen == turn_id
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(super) fn pending_claims(
    store: &MemoryStore,
    session_id: SessionId,
) -> Result<Vec<ToolClaim>, CoreError> {
    let mut pending: HashMap<ToolCallId, (u64, ToolClaim)> = HashMap::new();
    let mut after = 0;
    loop {
        let page = store.load_events(session_id, after, fcode_protocol::MAX_EVENT_PAGE)?;
        if page.is_empty() {
            break;
        }
        after = page.last().map_or(after, |event| event.seq);
        for event in page {
            let seq = event.seq;
            match event.kind {
                SessionEventKind::ToolCallRequested {
                    turn_id,
                    call_id,
                    tool,
                    arguments,
                    ..
                } => {
                    pending.insert(
                        call_id,
                        (
                            seq,
                            ToolClaim {
                                session_id,
                                turn_id,
                                call_id,
                                tool,
                                arguments,
                            },
                        ),
                    );
                }
                SessionEventKind::ToolCallCompleted { call_id, .. } => {
                    pending.remove(&call_id);
                }
                _ => {}
            }
        }
    }
    let mut claims: Vec<(u64, ToolClaim)> = pending.into_values().collect();
    claims.sort_by_key(|(seq, _)| *seq);
    Ok(claims.into_iter().map(|(_, claim)| claim).collect())
}

pub(super) fn load_history(
    store: &MemoryStore,
    session_id: SessionId,
) -> Result<Vec<ModelTurn>, CoreError> {
    struct PendingTool {
        local_id: String,
        provider_id: Option<String>,
        tool: String,
        reasoning: Option<String>,
        arguments: Value,
        output: Option<String>,
    }

    fn flush(turns: &mut Vec<ModelTurn>, pending: &mut Vec<PendingTool>) {
        if pending.is_empty() {
            return;
        }
        let calls = pending
            .iter()
            .map(|call| crate::backend::ModelToolCall {
                provider_call_id: call
                    .provider_id
                    .clone()
                    .unwrap_or_else(|| call.local_id.clone()),
                tool: call.tool.clone(),
                arguments: call.arguments.clone(),
            })
            .collect::<Vec<_>>();
        let reasoning = pending.iter().find_map(|call| call.reasoning.clone());
        turns.push(ModelTurn::assistant_calls(String::new(), reasoning, calls));
        for call in pending.drain(..) {
            turns.push(ModelTurn::tool_result(
                call.provider_id.unwrap_or(call.local_id),
                call.tool,
                call.output
                    .unwrap_or_else(|| "orphaned tool call recovered from the journal".to_string()),
            ));
        }
    }

    let events = store.recent_events(session_id, 400)?;
    let mut turns = Vec::new();
    let mut pending: Vec<PendingTool> = Vec::new();
    for event in events {
        match event.kind {
            SessionEventKind::UserMessage { text, .. } => {
                flush(&mut turns, &mut pending);
                turns.push(ModelTurn::user(text));
            }
            SessionEventKind::AssistantMessage {
                text, reasoning, ..
            } => {
                flush(&mut turns, &mut pending);
                turns.push(ModelTurn::assistant(text, reasoning));
            }
            SessionEventKind::ToolCallRequested {
                call_id,
                provider_call_id,
                reasoning,
                tool,
                arguments,
                ..
            } => {
                pending.push(PendingTool {
                    local_id: call_id.to_string(),
                    provider_id: provider_call_id,
                    tool,
                    reasoning,
                    arguments,
                    output: None,
                });
            }
            SessionEventKind::ToolCallCompleted {
                call_id,
                output,
                ok,
                ..
            } => {
                let id = call_id.to_string();
                if let Some(call) = pending
                    .iter_mut()
                    .find(|call| call.local_id == id || call.provider_id.as_deref() == Some(&id))
                {
                    call.output = Some(if ok {
                        output
                    } else {
                        format!("tool error: {output}")
                    });
                }
            }
            _ => flush(&mut turns, &mut pending),
        }
    }
    flush(&mut turns, &mut pending);
    let keep = turns.len().saturating_sub(MAX_HISTORY_MESSAGES);
    Ok(turns.split_off(keep))
}

pub(super) fn truncate(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let mut truncated: String = value.chars().take(max_chars).collect();
    truncated.push_str("… [truncated]");
    truncated
}

pub(super) fn canonical_workspace(cwd: &str) -> Result<PathBuf, CoreError> {
    if cwd.trim().is_empty() {
        return Err(CoreError::InvalidRequest("cwd must not be empty".into()));
    }
    let path = PathBuf::from(cwd);
    if !path.is_absolute() {
        return Err(CoreError::InvalidRequest("cwd must be absolute".into()));
    }
    // The workspace must already exist and be canonically resolvable. Falling
    // back to a lexical path would let an AppContainer/reparse-point denial
    // silently disable the symlink escape checks in the tool policy.
    let resolved = dunce::canonicalize(&path).map_err(|error| {
        CoreError::Workspace(format!(
            "cannot canonically resolve {}: {error}",
            path.display()
        ))
    })?;
    if !resolved.is_dir() {
        return Err(CoreError::Workspace(format!(
            "{} is not a directory",
            resolved.display()
        )));
    }
    Ok(resolved)
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn bare_journal_filename_resolves_to_an_absolute_path() {
        let path = canonical_db_path(Path::new("fcode.sqlite3")).expect("canonical");
        assert!(path.is_absolute());
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("fcode.sqlite3")
        );
    }
}
