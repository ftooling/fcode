// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Bounded, read-only lifecycle hooks for sessions, folders, compaction, and
//! sub-agent completion.
//!
//! Hooks are declared in `fcode-plugin.toml` and run as isolated child
//! processes with a strict timeout, bounded payload and output, a cleared
//! environment, and deterministic ordering across enabled plugins.

use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::manifest::PluginHookDef;

/// Lifecycle events that can trigger a plugin hook.
pub const LIFECYCLE_HOOK_EVENTS: &[&str] = &[
    "session_start",
    "prompt_sent",
    "file_changed",
    "before_compaction",
    "after_compaction",
    "subagent_end",
];

/// Actions a hook may perform.
pub const HOOK_ACTIONS: &[&str] = &["observe", "annotate", "warn", "block"];

/// Default per-hook timeout in milliseconds.
pub const HOOK_DEFAULT_TIMEOUT_MS: u64 = 5_000;
/// Minimum accepted per-hook timeout in milliseconds.
pub const HOOK_MIN_TIMEOUT_MS: u64 = 100;
/// Maximum accepted per-hook timeout in milliseconds.
pub const HOOK_MAX_TIMEOUT_MS: u64 = 15_000;
/// Maximum serialized event payload accepted by a hook in bytes.
pub const MAX_HOOK_PAYLOAD_BYTES: usize = 32 * 1024;
/// Maximum bytes retained from each hook output stream.
pub const MAX_HOOK_OUTPUT_BYTES: usize = 16 * 1024;
/// Maximum visible message length attached to one hook result.
pub const MAX_HOOK_MESSAGE_BYTES: usize = 2_048;
/// Maximum declared hooks in one manifest.
pub const MAX_PLUGIN_HOOKS: usize = 64;
/// Maximum arguments declared on one hook.
pub const MAX_HOOK_ARGS: usize = 32;
/// Maximum bytes accepted in one hook argument.
pub const MAX_HOOK_ARG_BYTES: usize = 1024;

/// Returns whether `event` is a known lifecycle hook event.
#[must_use]
pub fn is_lifecycle_event(event: &str) -> bool {
    LIFECYCLE_HOOK_EVENTS.contains(&event)
}

/// Returns whether `action` is a known lifecycle hook action.
#[must_use]
pub fn is_hook_action(action: &str) -> bool {
    HOOK_ACTIONS.contains(&action)
}

/// One resolved hook belonging to a ready plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifecycleHookTarget {
    /// Owning plugin name.
    pub plugin: String,
    /// Declared hook definition.
    pub hook: PluginHookDef,
    /// Capabilities declared by the owning plugin.
    pub capabilities: Vec<String>,
}

/// Outcome kind of one executed hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookOutcomeKind {
    /// Process (or declarative hook) completed successfully.
    Ok,
    /// Process failed to start or exited non-zero.
    Failed,
    /// Process exceeded its per-hook timeout and was terminated.
    TimedOut,
    /// Process exceeded the bounded stdout/stderr limit.
    OutputExceeded,
    /// Event payload exceeded [`MAX_HOOK_PAYLOAD_BYTES`].
    PayloadTooLarge,
    /// Required plugin capability was missing at invocation time.
    CapabilityDenied,
}

/// Structured result for one hook invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookResult {
    /// Owning plugin name.
    pub plugin: String,
    /// Hook name within the plugin.
    pub hook: String,
    /// Event that triggered the hook.
    pub event: String,
    /// Declared action (`observe`, `annotate`, `warn`, `block`).
    pub action: String,
    /// Structured outcome.
    pub status: HookOutcomeKind,
    /// True only when the hook completed successfully.
    pub ok: bool,
    /// True when this hook denied a safe-to-block lifecycle point.
    pub blocked: bool,
    /// Process exit code when a process ran to completion.
    pub exit_code: Option<i32>,
    /// Visible, bounded note or error message.
    pub message: Option<String>,
    /// Bounded stdout captured from the hook.
    pub stdout: String,
    /// Bounded stderr captured from the hook.
    pub stderr: String,
    /// Elapsed wall-clock duration in milliseconds.
    pub duration_ms: u64,
}

/// Aggregate result of dispatching one lifecycle event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookDispatchReport {
    /// Event that was dispatched.
    pub event: String,
    /// True when a `block` hook denied this lifecycle point.
    pub blocked: bool,
    /// Per-hook results in deterministic execution order.
    pub results: Vec<HookResult>,
}

impl HookDispatchReport {
    /// Build an empty report for an event with no matching hooks.
    #[must_use]
    pub fn empty(event: &str) -> Self {
        Self {
            event: event.to_string(),
            blocked: false,
            results: Vec::new(),
        }
    }

    /// Build a visible internal-error report for a failed dispatcher.
    #[must_use]
    pub fn internal_error(
        event: &str,
        plugin: &str,
        hook: &str,
        message: impl Into<String>,
    ) -> Self {
        let message = bound_message(&message.into());
        Self {
            event: event.to_string(),
            blocked: false,
            results: vec![HookResult {
                plugin: plugin.to_string(),
                hook: hook.to_string(),
                event: event.to_string(),
                action: "observe".to_string(),
                status: HookOutcomeKind::Failed,
                ok: false,
                blocked: false,
                exit_code: None,
                message: Some(message),
                stdout: String::new(),
                stderr: String::new(),
                duration_ms: 0,
            }],
        }
    }

    /// Whether any hook result is a visible error.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.results.iter().any(|result| !result.ok)
    }

    /// Visible messages for hooks that annotated, warned, blocked, or failed.
    #[must_use]
    pub fn visible_messages(&self) -> Vec<String> {
        self.results
            .iter()
            .filter_map(|result| {
                result
                    .message
                    .as_ref()
                    .map(|message| format!("[hook:{}/{}] {message}", result.plugin, result.hook))
            })
            .collect()
    }

    /// One-line visible reason when the report blocked the lifecycle point.
    #[must_use]
    pub fn block_message(&self) -> Option<String> {
        if !self.blocked {
            return None;
        }
        let messages = self.visible_messages();
        Some(if messages.is_empty() {
            format!("{} blocked by plugin hook", self.event)
        } else {
            messages.join("; ")
        })
    }
}

/// Dispatch lifecycle hooks synchronously in deterministic order.
///
/// Targets are expected to be sorted by plugin name then hook name. Each hook
/// receives the event JSON on stdin. The child environment is cleared and
/// seeded only with safe `PATH`/`HOME` variables (plus Windows essentials) and
/// the explicit `FCODE_HOOK_EVENT`, `FCODE_HOOK_PLUGIN`, and `FCODE_HOOK_NAME`
/// variables. Hooks can annotate, warn, or fail visibly, but can never widen a
/// session permission. Only `block` hooks on `before_compaction` can deny the
/// lifecycle point, and they fail closed with a visible error.
#[must_use]
pub fn run_lifecycle_hooks(
    targets: &[LifecycleHookTarget],
    event: &str,
    payload: &Value,
    workspace: &Path,
) -> HookDispatchReport {
    let mut report = HookDispatchReport::empty(event);
    if targets.is_empty() {
        return report;
    }

    let payload = with_event_field(event, payload);
    let payload_bytes = match serde_json::to_vec(&payload) {
        Ok(bytes) => bytes,
        Err(error) => {
            report.results = targets
                .iter()
                .map(|target| {
                    hook_error_result(
                        target,
                        event,
                        HookOutcomeKind::PayloadTooLarge,
                        format!("event payload could not be serialized: {error}"),
                        HookErrorDetails::empty(0),
                    )
                })
                .collect();
            report.blocked = report.results.iter().any(|result| result.blocked);
            return report;
        }
    };
    if payload_bytes.len() > MAX_HOOK_PAYLOAD_BYTES {
        let message = format!(
            "event payload exceeded {MAX_HOOK_PAYLOAD_BYTES} bytes ({} bytes)",
            payload_bytes.len()
        );
        report.results = targets
            .iter()
            .map(|target| {
                hook_error_result(
                    target,
                    event,
                    HookOutcomeKind::PayloadTooLarge,
                    message.clone(),
                    HookErrorDetails::empty(0),
                )
            })
            .collect();
        report.blocked = report.results.iter().any(|result| result.blocked);
        return report;
    }

    for target in targets {
        let result = run_one_hook(target, event, &payload_bytes, workspace);
        if result.blocked {
            report.blocked = true;
        }
        report.results.push(result);
    }
    report
}

fn with_event_field(event: &str, payload: &Value) -> Value {
    match payload {
        Value::Object(map) => {
            let mut map = map.clone();
            map.insert("event".to_string(), Value::String(event.to_string()));
            Value::Object(map)
        }
        other => json!({ "event": event, "data": other }),
    }
}

fn has_capability(target: &LifecycleHookTarget, capability: &str) -> bool {
    target
        .capabilities
        .iter()
        .any(|declared| declared == capability)
}

fn run_one_hook(
    target: &LifecycleHookTarget,
    event: &str,
    payload_bytes: &[u8],
    workspace: &Path,
) -> HookResult {
    let started = Instant::now();
    if !has_capability(target, "hooks.lifecycle") {
        return hook_error_result(
            target,
            event,
            HookOutcomeKind::CapabilityDenied,
            "missing required capability `hooks.lifecycle`".to_string(),
            HookErrorDetails::empty(elapsed_ms(started)),
        );
    }
    let Some(executable) = target.hook.executable.as_deref() else {
        return static_hook_result(target, event, elapsed_ms(started));
    };
    if !has_capability(target, "process") {
        return hook_error_result(
            target,
            event,
            HookOutcomeKind::CapabilityDenied,
            "missing required capability `process` for executable hook".to_string(),
            HookErrorDetails::empty(elapsed_ms(started)),
        );
    }
    if unsafe_executable(executable) {
        return hook_error_result(
            target,
            event,
            HookOutcomeKind::Failed,
            format!("invalid bare executable name `{executable}`"),
            HookErrorDetails::empty(elapsed_ms(started)),
        );
    }

    let timeout = Duration::from_millis(
        target
            .hook
            .timeout_ms
            .unwrap_or(HOOK_DEFAULT_TIMEOUT_MS)
            .clamp(HOOK_MIN_TIMEOUT_MS, HOOK_MAX_TIMEOUT_MS),
    );
    let outcome = run_hook_process(target, event, executable, payload_bytes, workspace, timeout);
    let duration_ms = elapsed_ms(started);
    let stdout_text = String::from_utf8_lossy(&outcome.stdout).into_owned();
    let stderr_text = String::from_utf8_lossy(&outcome.stderr).into_owned();

    match outcome.kind {
        HookOutcomeKind::Ok => {
            let note = success_note(target, event, &stdout_text);
            let blocked = false;
            let is_block_action = target.hook.action == "block";
            HookResult {
                plugin: target.plugin.clone(),
                hook: target.hook.name.clone(),
                event: event.to_string(),
                action: target.hook.action.clone(),
                status: HookOutcomeKind::Ok,
                ok: true,
                blocked,
                exit_code: outcome.exit_code,
                message: if is_block_action { None } else { note },
                stdout: stdout_text,
                stderr: stderr_text,
                duration_ms,
            }
        }
        HookOutcomeKind::TimedOut => hook_error_result(
            target,
            event,
            HookOutcomeKind::TimedOut,
            format!(
                "hook timed out after {}ms and was terminated",
                timeout.as_millis()
            ),
            HookErrorDetails {
                exit_code: outcome.exit_code,
                stdout: stdout_text,
                stderr: stderr_text,
                duration_ms,
            },
        ),
        HookOutcomeKind::OutputExceeded => hook_error_result(
            target,
            event,
            HookOutcomeKind::OutputExceeded,
            format!("hook output exceeded {MAX_HOOK_OUTPUT_BYTES} bytes per stream"),
            HookErrorDetails {
                exit_code: outcome.exit_code,
                stdout: stdout_text,
                stderr: stderr_text,
                duration_ms,
            },
        ),
        HookOutcomeKind::PayloadTooLarge | HookOutcomeKind::CapabilityDenied => hook_error_result(
            target,
            event,
            outcome.kind,
            outcome.message.unwrap_or_else(|| "hook failed".to_string()),
            HookErrorDetails {
                exit_code: outcome.exit_code,
                stdout: stdout_text,
                stderr: stderr_text,
                duration_ms,
            },
        ),
        HookOutcomeKind::Failed => {
            let reason = outcome
                .message
                .filter(|message| !message.trim().is_empty())
                .or_else(|| {
                    let stderr = stderr_text.trim();
                    (!stderr.is_empty()).then(|| bound_message(stderr))
                })
                .or_else(|| {
                    let stdout = stdout_text.trim();
                    (!stdout.is_empty()).then(|| bound_message(stdout))
                })
                .unwrap_or_else(|| match outcome.exit_code {
                    Some(code) => format!("hook exited with code {code}"),
                    None => "hook failed".to_string(),
                });
            hook_error_result(
                target,
                event,
                HookOutcomeKind::Failed,
                reason,
                HookErrorDetails {
                    exit_code: outcome.exit_code,
                    stdout: stdout_text,
                    stderr: stderr_text,
                    duration_ms,
                },
            )
        }
    }
}

fn static_hook_result(target: &LifecycleHookTarget, event: &str, duration_ms: u64) -> HookResult {
    let is_block = target.hook.action == "block";
    if is_block {
        return hook_error_result(
            target,
            event,
            HookOutcomeKind::Failed,
            "block hook requires an executable".to_string(),
            HookErrorDetails::empty(duration_ms),
        );
    }
    let message = static_note(target, event);
    HookResult {
        plugin: target.plugin.clone(),
        hook: target.hook.name.clone(),
        event: event.to_string(),
        action: target.hook.action.clone(),
        status: HookOutcomeKind::Ok,
        ok: true,
        blocked: false,
        exit_code: None,
        message,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms,
    }
}

fn static_note(target: &LifecycleHookTarget, event: &str) -> Option<String> {
    match target.hook.action.as_str() {
        "annotate" | "warn" => {
            let text = target.hook.message.trim();
            if text.is_empty() {
                None
            } else if target.hook.action == "warn" {
                Some(bound_message(&format!("warning on {event}: {text}")))
            } else {
                Some(bound_message(text))
            }
        }
        _ => None,
    }
}

fn success_note(target: &LifecycleHookTarget, event: &str, stdout: &str) -> Option<String> {
    let stdout = stdout.trim();
    match target.hook.action.as_str() {
        "annotate" => {
            let configured = target.hook.message.trim();
            let combined = match (configured.is_empty(), stdout.is_empty()) {
                (true, true) => return None,
                (false, true) => configured.to_string(),
                (true, false) => stdout.to_string(),
                (false, false) => format!("{configured}: {stdout}"),
            };
            Some(bound_message(&combined))
        }
        "warn" => {
            let configured = target.hook.message.trim();
            let combined = match (configured.is_empty(), stdout.is_empty()) {
                (true, true) => format!("warning on {event}"),
                (false, true) => configured.to_string(),
                (true, false) => stdout.to_string(),
                (false, false) => format!("{configured}: {stdout}"),
            };
            Some(bound_message(&format!("warning on {event}: {combined}")))
        }
        _ => None,
    }
}

struct HookErrorDetails {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
    duration_ms: u64,
}

impl HookErrorDetails {
    fn empty(duration_ms: u64) -> Self {
        Self {
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            duration_ms,
        }
    }
}

fn hook_error_result(
    target: &LifecycleHookTarget,
    event: &str,
    kind: HookOutcomeKind,
    message: String,
    details: HookErrorDetails,
) -> HookResult {
    let blocked = target.hook.action == "block" && event == "before_compaction";
    let message = if blocked {
        format!("blocked {event}: {message}")
    } else {
        message
    };
    HookResult {
        plugin: target.plugin.clone(),
        hook: target.hook.name.clone(),
        event: event.to_string(),
        action: target.hook.action.clone(),
        status: kind,
        ok: false,
        blocked,
        exit_code: details.exit_code,
        message: Some(bound_message(&message)),
        stdout: details.stdout,
        stderr: details.stderr,
        duration_ms: details.duration_ms,
    }
}

struct ProcessOutcome {
    kind: HookOutcomeKind,
    exit_code: Option<i32>,
    message: Option<String>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run_hook_process(
    target: &LifecycleHookTarget,
    event: &str,
    executable: &str,
    payload: &[u8],
    workspace: &Path,
    timeout: Duration,
) -> ProcessOutcome {
    let mut command = std::process::Command::new(executable);
    configure_isolated_environment(&mut command, target, event);
    command
        .current_dir(workspace)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    command.args(&target.hook.args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return ProcessOutcome {
                kind: HookOutcomeKind::Failed,
                exit_code: None,
                message: Some(format!("hook failed to start: {error}")),
                stdout: Vec::new(),
                stderr: Vec::new(),
            };
        }
    };
    #[cfg(windows)]
    let job = {
        use std::os::windows::io::AsRawHandle as _;
        match fcode_winjob::JobObject::create().and_then(|job| {
            job.assign(child.as_raw_handle())?;
            Ok(job)
        }) {
            Ok(job) => Some(job),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return ProcessOutcome {
                    kind: HookOutcomeKind::Failed,
                    exit_code: None,
                    message: Some(format!("hook Windows job setup failed: {error}")),
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                };
            }
        }
    };

    let stdin = child.stdin.take();
    let payload_owned = payload.to_vec();
    let _writer = stdin.map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&payload_owned);
            let _ = stdin.flush();
        })
    });
    let stdout = match child.stdout.take() {
        Some(stream) => stream,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return ProcessOutcome {
                kind: HookOutcomeKind::Failed,
                exit_code: None,
                message: Some("hook stdout unavailable".to_string()),
                stdout: Vec::new(),
                stderr: Vec::new(),
            };
        }
    };
    let stderr = match child.stderr.take() {
        Some(stream) => stream,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return ProcessOutcome {
                kind: HookOutcomeKind::Failed,
                exit_code: None,
                message: Some("hook stderr unavailable".to_string()),
                stdout: Vec::new(),
                stderr: Vec::new(),
            };
        }
    };
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel();
    let _stdout_reader = std::thread::spawn(move || {
        let _ = stdout_tx.send(drain_capped(stdout, MAX_HOOK_OUTPUT_BYTES));
    });
    let _stderr_reader = std::thread::spawn(move || {
        let _ = stderr_tx.send(drain_capped(stderr, MAX_HOOK_OUTPUT_BYTES));
    });

    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() >= deadline => {
                timed_out = true;
                #[cfg(unix)]
                {
                    let _ = fcode_winjob::kill_process_group(child.id());
                }
                #[cfg(windows)]
                if let Some(job) = &job {
                    let _ = job.terminate();
                }
                let _ = child.kill();
                break child.wait().ok();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(error) => {
                #[cfg(unix)]
                {
                    let _ = fcode_winjob::kill_process_group(child.id());
                }
                #[cfg(windows)]
                if let Some(job) = &job {
                    let _ = job.terminate();
                }
                let _ = child.kill();
                let _ = child.wait();
                return ProcessOutcome {
                    kind: HookOutcomeKind::Failed,
                    exit_code: None,
                    message: Some(format!("hook wait failed: {error}")),
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                };
            }
        }
    };
    #[cfg(windows)]
    if let Some(job) = &job {
        let _ = job.terminate();
    }
    #[cfg(windows)]
    drop(job);

    // Bound reader joins by the hook deadline (with a short grace window after
    // timeout teardown) so a child that escaped its process group cannot keep
    // the host waiting on an inherited pipe.
    let reader_deadline = if timed_out {
        Instant::now() + Duration::from_millis(50)
    } else {
        deadline
    };
    let receive = |rx: &std::sync::mpsc::Receiver<(Vec<u8>, bool)>| {
        let now = Instant::now();
        if now >= reader_deadline {
            rx.try_recv().ok()
        } else {
            rx.recv_timeout(reader_deadline - now).ok()
        }
    };
    let stdout_result = receive(&stdout_rx);
    let stderr_result = receive(&stderr_rx);
    if !timed_out && (stdout_result.is_none() || stderr_result.is_none()) {
        timed_out = true;
    }
    let (stdout_bytes, stdout_exceeded) = stdout_result.unwrap_or_default();
    let (stderr_bytes, stderr_exceeded) = stderr_result.unwrap_or_default();
    let exit_code = status.and_then(|status| status.code());
    let succeeded = !timed_out
        && !stdout_exceeded
        && !stderr_exceeded
        && status.is_some_and(|status| status.success());

    if timed_out {
        return ProcessOutcome {
            kind: HookOutcomeKind::TimedOut,
            exit_code,
            message: None,
            stdout: stdout_bytes,
            stderr: stderr_bytes,
        };
    }
    if stdout_exceeded || stderr_exceeded {
        return ProcessOutcome {
            kind: HookOutcomeKind::OutputExceeded,
            exit_code,
            message: None,
            stdout: stdout_bytes,
            stderr: stderr_bytes,
        };
    }
    if succeeded {
        ProcessOutcome {
            kind: HookOutcomeKind::Ok,
            exit_code,
            message: None,
            stdout: stdout_bytes,
            stderr: stderr_bytes,
        }
    } else {
        ProcessOutcome {
            kind: HookOutcomeKind::Failed,
            exit_code,
            message: None,
            stdout: stdout_bytes,
            stderr: stderr_bytes,
        }
    }
}

fn configure_isolated_environment(
    command: &mut std::process::Command,
    target: &LifecycleHookTarget,
    event: &str,
) {
    command.env_clear();
    for key in ["PATH", "HOME"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    #[cfg(windows)]
    for key in [
        "SystemRoot",
        "SYSTEMROOT",
        "PATHEXT",
        "COMSPEC",
        "USERPROFILE",
        "TEMP",
        "TMP",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command.env("FCODE_HOOK_EVENT", event);
    command.env("FCODE_HOOK_PLUGIN", &target.plugin);
    command.env("FCODE_HOOK_NAME", &target.hook.name);
}

fn drain_capped<R: std::io::Read>(mut reader: R, cap: usize) -> (Vec<u8>, bool) {
    let mut output = Vec::new();
    let mut exceeded = false;
    let mut buffer = [0u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if output.len().saturating_add(read) > cap {
                    exceeded = true;
                    let remaining = cap.saturating_sub(output.len());
                    output.extend_from_slice(&buffer[..remaining.min(read)]);
                } else {
                    output.extend_from_slice(&buffer[..read]);
                }
            }
        }
    }
    (output, exceeded)
}

fn unsafe_executable(exec: &str) -> bool {
    exec.is_empty() || exec.contains('/') || exec.contains('\\') || exec.contains("..")
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn bound_message(message: &str) -> String {
    let trimmed = message.trim();
    let mut end = trimmed.len().min(MAX_HOOK_MESSAGE_BYTES);
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(
        name: &str,
        event: &str,
        action: &str,
        executable: Option<&str>,
        args: &[&str],
        timeout_ms: Option<u64>,
        capabilities: &[&str],
    ) -> LifecycleHookTarget {
        LifecycleHookTarget {
            plugin: "demo".to_string(),
            hook: PluginHookDef {
                name: name.to_string(),
                event: event.to_string(),
                action: action.to_string(),
                message: String::new(),
                executable: executable.map(str::to_string),
                args: args.iter().map(|arg| (*arg).to_string()).collect(),
                timeout_ms,
            },
            capabilities: capabilities.iter().map(|cap| (*cap).to_string()).collect(),
        }
    }

    #[test]
    fn declarative_hooks_annotate_and_warn_without_executables() {
        let mut annotate = target(
            "note",
            "session_start",
            "annotate",
            None,
            &[],
            None,
            &["hooks.lifecycle"],
        );
        annotate.hook.message = "opened workspace".to_string();
        let mut warn = target(
            "warn",
            "prompt_sent",
            "warn",
            None,
            &[],
            None,
            &["hooks.lifecycle"],
        );
        warn.hook.message = "budget is low".to_string();

        let started = run_lifecycle_hooks(
            &[annotate],
            "session_start",
            &json!({"session_id": "s1"}),
            Path::new("."),
        );
        assert!(!started.has_errors());
        assert_eq!(
            started.visible_messages(),
            vec!["[hook:demo/note] opened workspace"]
        );

        let prompted = run_lifecycle_hooks(
            &[warn],
            "prompt_sent",
            &json!({"session_id": "s1"}),
            Path::new("."),
        );
        assert!(!prompted.has_errors());
        assert_eq!(
            prompted.visible_messages(),
            vec!["[hook:demo/warn] warning on prompt_sent: budget is low"]
        );
    }

    #[test]
    fn capability_gate_and_block_scope_cannot_widen_or_escalate() {
        // Declarative hook without `hooks.lifecycle` fails visibly.
        let denied = run_lifecycle_hooks(
            &[target(
                "missing-cap",
                "session_start",
                "annotate",
                None,
                &[],
                None,
                &[],
            )],
            "session_start",
            &json!({}),
            Path::new("."),
        );
        assert!(denied.has_errors());
        assert_eq!(denied.results[0].status, HookOutcomeKind::CapabilityDenied);
        assert!(!denied.blocked);

        // Executable hook without `process` fails visibly.
        let denied_exec = run_lifecycle_hooks(
            &[target(
                "missing-process",
                "before_compaction",
                "block",
                Some("sh"),
                &["-c", "exit 1"],
                None,
                &["hooks.lifecycle"],
            )],
            "before_compaction",
            &json!({}),
            Path::new("."),
        );
        assert!(denied_exec.has_errors());
        assert_eq!(
            denied_exec.results[0].status,
            HookOutcomeKind::CapabilityDenied
        );
        // A failing block hook fails closed on the only safe-to-block point.
        assert!(denied_exec.blocked);

        // A block action on another event never blocks even when it fails.
        let out_of_scope = run_lifecycle_hooks(
            &[target(
                "wrong-event",
                "prompt_sent",
                "block",
                Some("sh"),
                &["-c", "exit 1"],
                None,
                &["hooks.lifecycle", "process"],
            )],
            "prompt_sent",
            &json!({}),
            Path::new("."),
        );
        assert!(out_of_scope.has_errors());
        assert!(!out_of_scope.blocked);
        assert!(!out_of_scope.results[0].blocked);
    }

    #[test]
    fn payload_too_large_is_reported_per_hook() {
        let too_large = json!({"blob": "x".repeat(MAX_HOOK_PAYLOAD_BYTES + 10)});
        let report = run_lifecycle_hooks(
            &[target(
                "large",
                "prompt_sent",
                "observe",
                Some("cat"),
                &[],
                None,
                &["hooks.lifecycle", "process"],
            )],
            "prompt_sent",
            &too_large,
            Path::new("."),
        );
        assert_eq!(report.results.len(), 1);
        assert_eq!(report.results[0].status, HookOutcomeKind::PayloadTooLarge);
        assert!(report.has_errors());
        assert!(
            report.visible_messages()[0].contains("exceeded"),
            "{:?}",
            report.visible_messages()
        );
    }

    #[cfg(unix)]
    #[test]
    fn every_event_payload_is_delivered_on_stdin() {
        for event in LIFECYCLE_HOOK_EVENTS {
            let report = run_lifecycle_hooks(
                &[target(
                    "echo-payload",
                    event,
                    "observe",
                    Some("cat"),
                    &[],
                    None,
                    &["hooks.lifecycle", "process"],
                )],
                event,
                &json!({"probe": event}),
                Path::new("."),
            );
            assert!(!report.has_errors(), "{event}: {report:?}");
            let payload: Value = serde_json::from_str(&report.results[0].stdout)
                .unwrap_or_else(|error| panic!("{event}: invalid payload: {error}"));
            assert_eq!(payload["event"], json!(event));
            assert_eq!(payload["probe"], json!(event));
        }
    }

    #[cfg(unix)]
    #[test]
    fn timeout_kills_the_hook_process_group_and_reports_visibly() {
        let started = Instant::now();
        let report = run_lifecycle_hooks(
            &[target(
                "slow",
                "session_start",
                "observe",
                Some("sh"),
                &["-c", "sleep 10"],
                Some(HOOK_MIN_TIMEOUT_MS),
                &["hooks.lifecycle", "process"],
            )],
            "session_start",
            &json!({}),
            Path::new("."),
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "timeout must bound execution: {:?}",
            started.elapsed()
        );
        assert_eq!(report.results[0].status, HookOutcomeKind::TimedOut);
        assert!(!report.results[0].ok);
        assert!(
            report.results[0]
                .message
                .as_deref()
                .is_some_and(|message| message.contains("timed out")),
            "{:?}",
            report.results[0].message
        );
        assert!(report.has_errors());
        assert!(
            report.visible_messages()[0].contains("[hook:demo/slow]"),
            "{:?}",
            report.visible_messages()
        );
    }

    #[cfg(unix)]
    #[test]
    fn oversized_output_is_bounded_and_reported() {
        let report = run_lifecycle_hooks(
            &[target(
                "noisy",
                "after_compaction",
                "observe",
                Some("sh"),
                &["-c", "head -c 20000 /dev/zero | tr '\\0' x"],
                None,
                &["hooks.lifecycle", "process"],
            )],
            "after_compaction",
            &json!({}),
            Path::new("."),
        );
        assert_eq!(report.results[0].status, HookOutcomeKind::OutputExceeded);
        assert!(!report.results[0].ok);
        assert!(report.results[0].stdout.len() <= MAX_HOOK_OUTPUT_BYTES);
        assert!(
            report.results[0]
                .message
                .as_deref()
                .is_some_and(|message| message.contains("output exceeded"))
        );
        assert!(report.has_errors());
    }

    #[cfg(unix)]
    #[test]
    fn failing_hook_stderr_is_a_visible_error() {
        let report = run_lifecycle_hooks(
            &[target(
                "fails",
                "subagent_end",
                "observe",
                Some("sh"),
                &["-c", "echo boom >&2; exit 7"],
                None,
                &["hooks.lifecycle", "process"],
            )],
            "subagent_end",
            &json!({}),
            Path::new("."),
        );
        assert_eq!(report.results[0].status, HookOutcomeKind::Failed);
        assert_eq!(report.results[0].exit_code, Some(7));
        assert!(
            report.results[0]
                .message
                .as_deref()
                .is_some_and(|message| message.contains("boom"))
        );
        assert!(report.has_errors());
        assert!(
            report.visible_messages()[0].contains("boom"),
            "{:?}",
            report.visible_messages()
        );
    }

    #[cfg(unix)]
    #[test]
    fn hook_environment_is_isolated_to_safe_variables() {
        let report = run_lifecycle_hooks(
            &[target(
                "env-check",
                "file_changed",
                "observe",
                Some("env"),
                &[],
                None,
                &["hooks.lifecycle", "process"],
            )],
            "file_changed",
            &json!({}),
            Path::new("."),
        );
        assert!(!report.has_errors(), "{report:?}");
        let mut keys = std::collections::BTreeSet::new();
        for line in report.results[0].stdout.lines() {
            if let Some((key, _)) = line.split_once('=') {
                keys.insert(key.to_string());
            }
        }
        for key in &keys {
            assert!(
                matches!(
                    key.as_str(),
                    "PATH" | "HOME" | "FCODE_HOOK_EVENT" | "FCODE_HOOK_PLUGIN" | "FCODE_HOOK_NAME"
                ),
                "unexpected environment variable leaked to hook: {key}"
            );
        }
        assert!(keys.contains("FCODE_HOOK_EVENT"));
        assert!(
            report.results[0]
                .stdout
                .contains("FCODE_HOOK_EVENT=file_changed")
        );
        assert!(report.results[0].stdout.contains("FCODE_HOOK_PLUGIN=demo"));
        assert!(
            report.results[0]
                .stdout
                .contains("FCODE_HOOK_NAME=env-check")
        );
    }
}
