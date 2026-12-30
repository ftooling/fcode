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

/// How long the writer lock waits for a lagging release before declaring the
/// journal owned by another engine. The OS frees a record lock when the
/// previous owner's last handle closes, which can take seconds on a slow or
/// busy disk during a fast daemon restart. Tests use the inner wait argument
/// to keep live-owner refusal fast.
pub(super) const WRITER_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
/// Poll interval while the previous writer releases its handle.
const WRITER_LOCK_POLL: std::time::Duration = std::time::Duration::from_millis(25);

pub(super) fn acquire_writer_lock_with_wait(
    path: &Path,
    wait: std::time::Duration,
    mut on_contention: impl FnMut(),
) -> Result<File, CoreError> {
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
    // A held lock is a real contention signal, so retry only on lock-busy
    // errors and keep the wait bounded: a live second engine is still
    // refused once the wait window closes.
    let deadline = std::time::Instant::now() + wait;
    loop {
        match file.try_lock_exclusive() {
            Ok(()) => return Ok(file),
            Err(error) if !is_lock_busy(&error) => {
                return Err(CoreError::Workspace(format!("journal lock: {error}")));
            }
            Err(_) => {
                on_contention();
                let now = std::time::Instant::now();
                if now >= deadline {
                    break;
                }
                std::thread::sleep(WRITER_LOCK_POLL.min(deadline - now));
            }
        }
    }
    // The wait window closed: contention now means a live second engine.
    match file.try_lock_exclusive() {
        Ok(()) => Ok(file),
        Err(error) if is_lock_busy(&error) => Err(CoreError::Workspace(format!(
            "journal {} is already owned by another engine (the fcode daemon or another fcode app); close the other app or stop its daemon (press Ctrl+C in the terminal running `fcode daemon`, or Quit fcode from the desktop tray), then try again",
            path.display()
        ))),
        Err(error) => Err(CoreError::Workspace(format!("journal lock: {error}"))),
    }
}

/// Whether a failed `try_lock_exclusive` means "someone else holds it"
/// (retryable) rather than "the lock could not be attempted at all".
/// POSIX record locks report contention as `EAGAIN`/`EACCES`; the Windows
/// lock call surfaces contention as an OS error without a stable
/// `ErrorKind`, so any rejection counts as contention there.
fn is_lock_busy(error: &std::io::Error) -> bool {
    if cfg!(windows) {
        true
    } else {
        matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::PermissionDenied
        )
    }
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
        thought_signature: Option<String>,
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
                thought_signature: call.thought_signature.clone(),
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
                thought_signature,
                tool,
                arguments,
                ..
            } => {
                pending.push(PendingTool {
                    local_id: call_id.to_string(),
                    provider_id: provider_call_id,
                    tool,
                    reasoning,
                    thought_signature,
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

/// Number of micro-USD in one USD.
pub(super) const MICRO_USD_PER_USD: u128 = 1_000_000;

/// Conservative micro-USD estimate for one model step, shared by the spend-cap
/// checks and the journal spend reconstruction.
///
/// The blended rate is $3/M input and $15/M output, which is exactly 3 and 15
/// micro-USD per token respectively. Integer arithmetic keeps repeated step
/// sums exact (for example `10 * $0.30 == $3.00`).
pub(super) fn estimate_conservative_cost_micro_usd(model: &str, usage: TokenUsage) -> u128 {
    let lower = model.to_ascii_lowercase();
    if lower.ends_with(":free")
        || lower.contains("ollama/")
        || lower.contains("lmstudio/")
        || lower.contains("llamacpp/")
        || lower.contains("local/")
    {
        return 0;
    }
    let input = u128::from(usage.input_tokens);
    let output = u128::from(usage.output_tokens);
    input
        .saturating_mul(3)
        .saturating_add(output.saturating_mul(15))
}

/// Convert a finite USD amount to rounded micro-USD, clamping invalid or huge
/// values to a safe endpoint. Used for costs reconstructed through the public
/// floating-point API.
pub(super) fn cost_usd_to_micro_usd(value: f64) -> u128 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let scaled = (value * MICRO_USD_PER_USD as f64).round();
    if !scaled.is_finite() {
        return u128::MAX;
    }
    scaled as u128
}

/// Convert a configured USD cap to rounded micro-USD. Non-finite and
/// non-positive caps are invalid, matching the previous filter semantics.
pub(super) fn cap_usd_to_micro_usd(value: f64) -> Option<u128> {
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    Some(cost_usd_to_micro_usd(value).max(1))
}

/// Convert exact micro-USD back to USD for display and public readouts.
pub(super) fn micro_usd_to_usd(value: u128) -> f64 {
    value as f64 / MICRO_USD_PER_USD as f64
}

/// Exact journal spend reconstruction plus its integer micro-USD cost.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct JournalSpend {
    pub(super) spend: SessionSpend,
    pub(super) cost_micro_usd: u128,
}

/// Reconstruct the cumulative token usage and estimated spend of a session
/// from its durable journal.
///
/// The journal is the single source of truth, so the totals survive daemon and
/// process restarts without a separate running-balance column that could drift
/// from the events it summarizes.
///
/// Each turn takes the per-metric maximum of its summed `StepCompleted` events
/// and its `AssistantMessage` usage. A normal turn's step events dominate, a
/// legacy journal with no step telemetry still uses the assistant message, and
/// a partial `StepCompleted` journal failure can never undercount the recorded
/// turn. Costs are summed as exact integer micro-USD so iteration order and
/// floating-point drift cannot move a total below an exact cap.
///
/// # Errors
///
/// Returns a store error when a journal page cannot be read.
pub(super) fn session_spend_from_journal(
    store: &MemoryStore,
    session_id: SessionId,
) -> Result<JournalSpend, CoreError> {
    let mut step_cost: HashMap<TurnId, u128> = HashMap::new();
    let mut step_tokens: HashMap<TurnId, (u64, u64, u64)> = HashMap::new();
    let mut assistant_usage: HashMap<TurnId, (String, TokenUsage)> = HashMap::new();
    let mut after = 0_u64;
    loop {
        let page = store.load_events(session_id, after, fcode_protocol::MAX_EVENT_PAGE)?;
        if page.is_empty() {
            break;
        }
        after = page.last().map_or(after, |event| event.seq);
        for event in page {
            match event.kind {
                SessionEventKind::StepCompleted {
                    turn_id,
                    model,
                    usage,
                    ..
                } => {
                    let cost = step_cost.entry(turn_id).or_insert(0);
                    *cost =
                        cost.saturating_add(estimate_conservative_cost_micro_usd(&model, usage));
                    let tokens = step_tokens.entry(turn_id).or_insert((0, 0, 0));
                    tokens.0 = tokens.0.saturating_add(usage.input_tokens);
                    tokens.1 = tokens.1.saturating_add(usage.output_tokens);
                    tokens.2 = tokens
                        .2
                        .saturating_add(usage.cached_input_tokens.unwrap_or(0));
                }
                SessionEventKind::AssistantMessage {
                    turn_id,
                    model,
                    usage: Some(usage),
                    ..
                } => {
                    assistant_usage.entry(turn_id).or_insert((model, usage));
                }
                SessionEventKind::AssistantMessage { .. } => {}
                _ => {}
            }
        }
    }
    let mut spend = SessionSpend::default();
    let mut total_cost_micro_usd = 0_u128;
    let mut turns: std::collections::BTreeSet<TurnId> = step_cost.keys().copied().collect();
    turns.extend(assistant_usage.keys().copied());
    for turn_id in turns {
        let step_cost_micro_usd = step_cost.get(&turn_id).copied().unwrap_or(0);
        let (step_input, step_output, step_cached) =
            step_tokens.get(&turn_id).copied().unwrap_or((0, 0, 0));
        let (assistant_cost_micro_usd, assistant_input, assistant_output, assistant_cached) =
            match assistant_usage.get(&turn_id) {
                Some((model, usage)) => (
                    estimate_conservative_cost_micro_usd(model, *usage),
                    usage.input_tokens,
                    usage.output_tokens,
                    usage.cached_input_tokens.unwrap_or(0),
                ),
                None => (0, 0, 0, 0),
            };
        total_cost_micro_usd =
            total_cost_micro_usd.saturating_add(step_cost_micro_usd.max(assistant_cost_micro_usd));
        spend.input_tokens = spend
            .input_tokens
            .saturating_add(step_input.max(assistant_input));
        spend.output_tokens = spend
            .output_tokens
            .saturating_add(step_output.max(assistant_output));
        spend.cached_input_tokens = spend
            .cached_input_tokens
            .saturating_add(step_cached.max(assistant_cached));
    }
    spend.estimated_cost_usd = micro_usd_to_usd(total_cost_micro_usd);
    Ok(JournalSpend {
        spend,
        cost_micro_usd: total_cost_micro_usd,
    })
}

pub(super) fn truncate(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let mut truncated: String = value.chars().take(max_chars).collect();
    truncated.push_str("… [truncated]");
    truncated
}

/// Stored placeholder title for a session that has no user-facing title yet.
pub(super) const UNTITLED_TITLE: &str = "New session";
/// Older localized placeholders treated as untitled during migration.
const LEGACY_UNTITLED_TITLES: &[&str] = &["yeni oturum"];

fn is_placeholder_title(title: &str) -> bool {
    let trimmed = title.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case(UNTITLED_TITLE)
        || LEGACY_UNTITLED_TITLES
            .iter()
            .any(|legacy| trimmed.eq_ignore_ascii_case(legacy))
}

pub(super) fn workspace_basename(cwd: &str) -> String {
    cwd.trim()
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

pub(super) fn is_untitled_title(title: &str, cwd: &str) -> bool {
    let trimmed = title.trim();
    if is_placeholder_title(trimmed) {
        return true;
    }
    let workspace = workspace_basename(cwd);
    !workspace.is_empty() && trimmed.eq_ignore_ascii_case(&workspace)
}

fn collapse_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cap_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let truncated: String = value.chars().take(max_chars).collect();
    let cut = truncated
        .rfind(char::is_whitespace)
        .filter(|index| *index >= max_chars / 2)
        .map_or(truncated.as_str(), |index| &truncated[..index]);
    cut.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-'))
        .to_string()
}

/// Deterministic, prompt-derived provisional title shown immediately after the
/// first user message. It is never the workspace folder name alone.
pub(super) fn provisional_title(prompt: &str, cwd: &str) -> String {
    let joined = prompt
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let cleaned = collapse_whitespace(
        &joined
            .trim_start_matches(['#', '*', '-', '>', '`', ' '])
            .trim_matches('`')
            .replace('`', ""),
    );
    if cleaned.is_empty() {
        return UNTITLED_TITLE.to_string();
    }
    let mut title = cap_chars(&cleaned, 72);
    let workspace = workspace_basename(cwd);
    if title.is_empty() {
        return UNTITLED_TITLE.to_string();
    }
    if title.eq_ignore_ascii_case(&workspace) || is_placeholder_title(&title) {
        title = format!("Task: {}", cap_chars(&title, 64));
    }
    title
}

/// Validate a user-supplied rename (slash `/rename` or Desktop modal).
fn strip_title_markdown(raw: &str) -> String {
    raw.trim_matches(|c: char| matches!(c, '`' | '*' | '_' | '~' | '#' | '>' | '-'))
        .replace(['`', '*', '~'], "")
}

pub(super) fn sanitize_manual_title(raw: &str) -> Result<String, String> {
    if raw.chars().any(char::is_control) {
        return Err("title must not contain control characters".to_string());
    }
    let title = collapse_whitespace(&strip_title_markdown(raw));
    if title.is_empty() {
        return Err("title must not be empty".to_string());
    }
    if title.chars().count() > 100 {
        return Err("title must be at most 100 characters".to_string());
    }
    Ok(title)
}

/// Normalize the first line of a model-generated title. Returns `None` when the
/// response is empty or still looks like the untitled placeholder.
pub(super) fn sanitize_generated_title(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line
        .strip_prefix("Title:")
        .or_else(|| line.strip_prefix("title:"))
        .unwrap_or(line)
        .trim();
    let stripped = line
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '*' | '#' | ' '))
        .trim_end_matches(['.', ':', ';'])
        .replace('`', "");
    let collapsed = collapse_whitespace(&stripped);
    if collapsed.chars().count() < 2 || is_placeholder_title(&collapsed) {
        return None;
    }
    let words: Vec<&str> = collapsed.split_whitespace().take(6).collect();
    let limited = cap_chars(&words.join(" "), 80);
    let final_title = limited.trim_matches(|c: char| matches!(c, '"' | '\'' | ' '));
    if final_title.chars().count() < 2 {
        None
    } else {
        Some(final_title.to_string())
    }
}

#[cfg(test)]
mod title_tests {
    use super::*;

    #[test]
    fn provisional_title_is_prompt_summary_and_never_workspace_name() {
        let title = provisional_title(
            "  Please fix the login retry flow\nin the auth module  ",
            "/workspace/fcode",
        );
        assert_eq!(title, "Please fix the login retry flow in the auth module");
        assert_eq!(
            provisional_title("fcode", "/workspace/fcode"),
            "Task: fcode"
        );
        assert_eq!(provisional_title("   ", "/workspace/fcode"), UNTITLED_TITLE);
        let long = provisional_title(&"word ".repeat(80), "/workspace/demo");
        assert!(long.chars().count() <= 72, "provisional title is bounded");
    }

    #[test]
    fn is_untitled_title_recognises_placeholder_and_workspace() {
        assert!(is_untitled_title("New session", "/workspace/fcode"));
        assert!(is_untitled_title("fcode", "/workspace/fcode"));
        assert!(is_untitled_title("", "/workspace/fcode"));
        assert!(!is_untitled_title("Fix login flow", "/workspace/fcode"));
    }

    #[test]
    fn generated_title_sanitizer_is_strict_and_bounded() {
        assert_eq!(
            sanitize_generated_title("Title: \"Fix Login Retry Flow\"\n"),
            Some("Fix Login Retry Flow".to_string())
        );
        assert_eq!(
            sanitize_generated_title("one two three four five six seven eight"),
            Some("one two three four five six".to_string())
        );
        assert_eq!(sanitize_generated_title("\n  \n"), None);
        assert_eq!(sanitize_generated_title("New session"), None);
    }

    #[test]
    fn manual_title_validation_trims_and_rejects_bad_input() {
        assert_eq!(
            sanitize_manual_title("  Fix   login  ").expect("valid"),
            "Fix login"
        );
        assert!(sanitize_manual_title("").is_err());
        assert!(sanitize_manual_title("line\nbreak").is_err());
        assert!(sanitize_manual_title(&"x".repeat(101)).is_err());
    }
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

#[cfg(test)]
mod lock_tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn writer_lock_waits_for_a_signalled_release() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("engine.sqlite3");
        let held =
            acquire_writer_lock_with_wait(&db, Duration::from_secs(5), || {}).expect("hold lock");
        let (contended_tx, contended_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let owner = std::thread::spawn(move || {
            release_rx.recv().expect("release signal");
            drop(held);
        });
        let opener = std::thread::spawn(move || {
            acquire_writer_lock_with_wait(&db, Duration::from_secs(5), || {
                let _ = contended_tx.send(());
            })
        });
        contended_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("contention observed before release");
        release_tx.send(()).expect("signal owner to release");
        let lock = opener
            .join()
            .expect("opener thread")
            .expect("lock acquired after release");
        drop(lock);
        owner.join().expect("owner thread");
    }
}
