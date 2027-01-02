// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Bounded, read-only lifecycle hooks for sessions, compaction, and sub-agent
//! completion.
//!
//! Hooks are declared in `fcode-plugin.toml` and run as isolated child
//! processes with a strict timeout, bounded payload and output, a cleared
//! environment, and deterministic ordering across enabled plugins.

use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
    ///
    /// When `fail_closed` is set on `before_compaction`, the report is marked
    /// blocked so a guard cannot be bypassed by a host-side dispatch failure.
    #[must_use]
    pub fn internal_error(
        event: &str,
        plugin: &str,
        hook: &str,
        message: impl Into<String>,
        fail_closed: bool,
    ) -> Self {
        let blocked = fail_closed && event == "before_compaction";
        let raw = message.into();
        let message = if blocked {
            bound_message(&format!("blocked {event}: {raw}"))
        } else {
            bound_message(&raw)
        };
        Self {
            event: event.to_string(),
            blocked,
            results: vec![HookResult {
                plugin: plugin.to_string(),
                hook: hook.to_string(),
                event: event.to_string(),
                action: if blocked { "block" } else { "observe" }.to_string(),
                status: HookOutcomeKind::Failed,
                ok: false,
                blocked,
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
        let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_one_hook(target, event, &payload_bytes, workspace)
        })) {
            Ok(result) => result,
            Err(_) => hook_error_result(
                target,
                event,
                HookOutcomeKind::Failed,
                "hook panicked while executing".to_string(),
                HookErrorDetails::empty(0),
            ),
        };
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
        let configured = target.hook.message.trim();
        let detail = message.trim();
        let reason = match (configured.is_empty(), detail.is_empty()) {
            (true, _) => detail.to_string(),
            (false, true) => configured.to_string(),
            (false, false) if configured == detail => configured.to_string(),
            (false, false) => format!("{configured}: {detail}"),
        };
        format!("blocked {event}: {reason}")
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

struct ChildGuard {
    #[cfg(unix)]
    pid: u32,
    child: Option<std::process::Child>,
    #[cfg(windows)]
    job: Option<fcode_winjob::JobObject>,
}

impl ChildGuard {
    #[cfg(not(windows))]
    fn new(child: std::process::Child) -> Self {
        Self {
            #[cfg(unix)]
            pid: child.id(),
            child: Some(child),
        }
    }

    #[cfg(windows)]
    fn new(child: std::process::Child, job: fcode_winjob::JobObject) -> Self {
        Self {
            child: Some(child),
            job: Some(job),
        }
    }

    fn child_mut(&mut self) -> &mut std::process::Child {
        self.child.as_mut().expect("hook child handle")
    }

    fn terminate_descendants(&self) {
        #[cfg(unix)]
        {
            let _ = fcode_winjob::kill_process_group(self.pid);
        }
        #[cfg(windows)]
        if let Some(job) = &self.job {
            let _ = job.terminate();
        }
    }

    fn kill_and_reap(&mut self) -> Option<std::process::ExitStatus> {
        self.terminate_descendants();
        let mut child = self.child.take()?;
        let _ = child.kill();
        child.wait().ok()
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.terminate_descendants();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn failed_outcome(message: String) -> ProcessOutcome {
    ProcessOutcome {
        kind: HookOutcomeKind::Failed,
        exit_code: None,
        message: Some(message),
        stdout: Vec::new(),
        stderr: Vec::new(),
    }
}

fn early_failure(
    guard: &mut ChildGuard,
    writer: &mut Option<std::thread::JoinHandle<()>>,
    message: String,
) -> ProcessOutcome {
    let status = guard.kill_and_reap();
    if let Some(handle) = writer.take() {
        join_writer(handle);
    }
    ProcessOutcome {
        kind: HookOutcomeKind::Failed,
        exit_code: status.and_then(|status| status.code()),
        message: Some(message),
        stdout: Vec::new(),
        stderr: Vec::new(),
    }
}

fn spawn_reader<R>(
    name: &str,
    reader: R,
    cap: usize,
    tx: std::sync::mpsc::Sender<(Vec<u8>, bool)>,
    exceeded: Arc<AtomicBool>,
) -> std::io::Result<std::thread::JoinHandle<()>>
where
    R: std::io::Read + Send + 'static,
{
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            let _ = tx.send(drain_capped(reader, cap, &exceeded));
        })
}

fn join_reader(handle: std::thread::JoinHandle<()>, received: bool) {
    if received || handle.is_finished() {
        let _ = handle.join();
    }
}

fn join_writer(handle: std::thread::JoinHandle<()>) {
    let deadline = Instant::now() + Duration::from_millis(100);
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = handle.join();
}

#[cfg(test)]
fn test_sandbox_helper_override() -> &'static std::sync::Mutex<Option<std::path::PathBuf>> {
    static OVERRIDE: std::sync::OnceLock<std::sync::Mutex<Option<std::path::PathBuf>>> =
        std::sync::OnceLock::new();
    OVERRIDE.get_or_init(|| std::sync::Mutex::new(None))
}

fn resolve_hook_sandbox_helper() -> Option<std::path::PathBuf> {
    #[cfg(test)]
    {
        if let Some(path) = test_sandbox_helper_override()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            if path.as_os_str() == "<missing-sandbox-helper>" {
                return None;
            }
            return Some(path);
        }
    }
    fcode_winjob::sandbox_spec::resolve_sandbox_helper()
}

fn sandboxed_hook_command(
    executable: &str,
    args: &[String],
    workspace: &Path,
) -> Result<std::process::Command, String> {
    let helper = resolve_hook_sandbox_helper().ok_or_else(|| {
        "sandbox helper is not available; hook execution fails closed".to_string()
    })?;
    let mut command = std::process::Command::new(helper);
    command
        .arg("sandbox-exec")
        .arg("--no-network")
        // `--quiet` keeps the helper's startup diagnostic out of the hook's
        // captured stderr, so a silent failing hook reports its own exit
        // reason instead of `fcode sandbox: <kind>`.
        .arg("--quiet")
        .arg(workspace)
        .arg("--")
        .arg(executable)
        .args(args);
    Ok(command)
}

fn run_hook_process(
    target: &LifecycleHookTarget,
    event: &str,
    executable: &str,
    payload: &[u8],
    workspace: &Path,
    timeout: Duration,
) -> ProcessOutcome {
    let mut command = match sandboxed_hook_command(executable, &target.hook.args, workspace) {
        Ok(command) => command,
        Err(error) => return failed_outcome(error),
    };
    configure_isolated_environment(&mut command, target, event);
    command
        .current_dir(workspace)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }

    #[cfg(windows)]
    let job = match fcode_winjob::JobObject::create() {
        Ok(job) => job,
        Err(error) => {
            return failed_outcome(format!("hook Windows job setup failed: {error}"));
        }
    };
    #[cfg(windows)]
    let mut guard = {
        if let Err(error) = fcode_winjob::clear_standard_handle_inheritance() {
            return failed_outcome(format!("hook Windows handle setup failed: {error}"));
        }
        match job.spawn_suspended(&mut command) {
            Ok(child) => ChildGuard::new(child, job),
            Err(error) => {
                drop(job);
                return failed_outcome(format!("hook failed to start: {error}"));
            }
        }
    };
    #[cfg(not(windows))]
    let mut guard = match command.spawn() {
        Ok(child) => ChildGuard::new(child),
        Err(error) => {
            return failed_outcome(format!("hook failed to start: {error}"));
        }
    };

    let stdin = guard.child_mut().stdin.take();
    let mut writer = match stdin {
        Some(mut stdin) => {
            let payload_owned = payload.to_vec();
            match std::thread::Builder::new()
                .name("fcode-hook-stdin".to_string())
                .spawn(move || {
                    let _ = stdin.write_all(&payload_owned);
                    let _ = stdin.flush();
                }) {
                Ok(handle) => Some(handle),
                Err(error) => {
                    let status = guard.kill_and_reap();
                    return ProcessOutcome {
                        kind: HookOutcomeKind::Failed,
                        exit_code: status.and_then(|status| status.code()),
                        message: Some(format!("hook stdin writer thread failed to start: {error}")),
                        stdout: Vec::new(),
                        stderr: Vec::new(),
                    };
                }
            }
        }
        None => None,
    };
    let stdout = match guard.child_mut().stdout.take() {
        Some(stream) => stream,
        None => {
            return early_failure(
                &mut guard,
                &mut writer,
                "hook stdout unavailable".to_string(),
            );
        }
    };
    let stderr = match guard.child_mut().stderr.take() {
        Some(stream) => stream,
        None => {
            return early_failure(
                &mut guard,
                &mut writer,
                "hook stderr unavailable".to_string(),
            );
        }
    };
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel();
    let output_exceeded = Arc::new(AtomicBool::new(false));
    let stdout_reader = match spawn_reader(
        "fcode-hook-stdout",
        stdout,
        MAX_HOOK_OUTPUT_BYTES,
        stdout_tx,
        Arc::clone(&output_exceeded),
    ) {
        Ok(handle) => handle,
        Err(error) => {
            return early_failure(
                &mut guard,
                &mut writer,
                format!("hook stdout reader thread failed to start: {error}"),
            );
        }
    };
    let stderr_reader = match spawn_reader(
        "fcode-hook-stderr",
        stderr,
        MAX_HOOK_OUTPUT_BYTES,
        stderr_tx,
        Arc::clone(&output_exceeded),
    ) {
        Ok(handle) => handle,
        Err(error) => {
            let status = guard.kill_and_reap();
            let _ = stdout_reader.join();
            if let Some(handle) = writer.take() {
                join_writer(handle);
            }
            return ProcessOutcome {
                kind: HookOutcomeKind::Failed,
                exit_code: status.and_then(|status| status.code()),
                message: Some(format!(
                    "hook stderr reader thread failed to start: {error}"
                )),
                stdout: Vec::new(),
                stderr: Vec::new(),
            };
        }
    };

    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let mut output_limit_hit = false;
    let mut wait_error = None;
    let status = loop {
        match guard.child_mut().try_wait() {
            Ok(Some(exit)) => {
                guard.child = None;
                break Some(exit);
            }
            Ok(None) if output_exceeded.load(Ordering::Acquire) => {
                output_limit_hit = true;
                break guard.kill_and_reap();
            }
            Ok(None) if Instant::now() >= deadline => {
                timed_out = true;
                break guard.kill_and_reap();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(error) => {
                wait_error = Some(error);
                break guard.kill_and_reap();
            }
        }
    };
    // Kill any background descendant still holding inherited pipes after a
    // normal exit or teardown so readers reach EOF promptly.
    guard.terminate_descendants();

    // Bound reader receives after teardown so a descendant that escaped the
    // process group can never stall the host or turn a clean exit into a
    // false timeout.
    let reader_deadline = Instant::now() + Duration::from_millis(100);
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
    let reader_timed_out = stdout_result.is_none() || stderr_result.is_none();
    if reader_timed_out {
        // A descendant can keep inherited pipes open after the leader exits.
        // Terminate the whole group/job again and report timeout instead of
        // leaving orphaned readers behind the dispatch.
        guard.terminate_descendants();
        timed_out = true;
    }
    join_reader(stdout_reader, stdout_result.is_some());
    join_reader(stderr_reader, stderr_result.is_some());
    if let Some(handle) = writer.take() {
        join_writer(handle);
    }

    let output_complete = stdout_result.is_some() && stderr_result.is_some();
    let (stdout_bytes, stdout_exceeded) = stdout_result.unwrap_or_default();
    let (stderr_bytes, stderr_exceeded) = stderr_result.unwrap_or_default();
    let exit_code = status.and_then(|status| status.code());
    if let Some(error) = wait_error {
        return ProcessOutcome {
            kind: HookOutcomeKind::Failed,
            exit_code,
            message: Some(format!("hook wait failed: {error}")),
            stdout: stdout_bytes,
            stderr: stderr_bytes,
        };
    }
    let output_exceeded_hit = output_limit_hit || stdout_exceeded || stderr_exceeded;
    if timed_out {
        return ProcessOutcome {
            kind: HookOutcomeKind::TimedOut,
            exit_code,
            message: None,
            stdout: stdout_bytes,
            stderr: stderr_bytes,
        };
    }
    if !output_complete {
        return ProcessOutcome {
            kind: HookOutcomeKind::Failed,
            exit_code,
            message: Some("hook output collection did not complete after teardown".to_string()),
            stdout: stdout_bytes,
            stderr: stderr_bytes,
        };
    }
    if output_exceeded_hit {
        return ProcessOutcome {
            kind: HookOutcomeKind::OutputExceeded,
            exit_code,
            message: None,
            stdout: stdout_bytes,
            stderr: stderr_bytes,
        };
    }
    let succeeded = status.is_some_and(|status| status.success());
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

fn drain_capped<R: std::io::Read>(
    mut reader: R,
    cap: usize,
    exceeded: &AtomicBool,
) -> (Vec<u8>, bool) {
    let mut output = Vec::new();
    let mut over = false;
    let mut buffer = [0u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if output.len().saturating_add(read) > cap {
                    over = true;
                    let remaining = cap.saturating_sub(output.len());
                    output.extend_from_slice(&buffer[..remaining.min(read)]);
                    exceeded.store(true, Ordering::Release);
                    break;
                }
                output.extend_from_slice(&buffer[..read]);
            }
        }
    }
    (output, over)
}

fn unsafe_executable(exec: &str) -> bool {
    exec.is_empty() || exec.contains('/') || exec.contains('\\') || exec.contains("..")
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn bound_message(message: &str) -> String {
    let sanitized: String = message
        .chars()
        .map(|ch| {
            let code = ch as u32;
            if code <= 0x1f || (0x7f..=0x9f).contains(&code) {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let trimmed = sanitized.trim();
    let mut end = trimmed.len().min(MAX_HOOK_MESSAGE_BYTES);
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    fn sandbox_helper_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    #[cfg(unix)]
    struct SandboxHelperGuard {
        _lock: std::sync::MutexGuard<'static, ()>,
        _dir: tempfile::TempDir,
    }

    #[cfg(unix)]
    impl Drop for SandboxHelperGuard {
        fn drop(&mut self) {
            *test_sandbox_helper_override()
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    #[cfg(unix)]
    fn install_sandbox_helper_script() -> SandboxHelperGuard {
        let guard = sandbox_helper_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let helper = dir.path().join("fcode-sandbox-helper.sh");
        std::fs::write(
            &helper,
            concat!(
                "#!/bin/sh\n",
                "while [ \"$#\" -gt 0 ]; do\n",
                "  if [ \"$1\" = \"--\" ]; then\n",
                "    shift\n",
                "    exec /usr/bin/env -i ",
                "PATH=\"$PATH\" HOME=\"$HOME\" ",
                "FCODE_HOOK_EVENT=\"$FCODE_HOOK_EVENT\" ",
                "FCODE_HOOK_PLUGIN=\"$FCODE_HOOK_PLUGIN\" ",
                "FCODE_HOOK_NAME=\"$FCODE_HOOK_NAME\" \"$@\"\n",
                "  fi\n",
                "  shift\n",
                "done\n",
                "echo missing -- >&2\n",
                "exit 127\n",
            ),
        )
        .expect("write helper");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&helper).expect("meta").permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&helper, perms).expect("chmod");
        }
        *test_sandbox_helper_override()
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(helper.clone());
        SandboxHelperGuard {
            _lock: guard,
            _dir: dir,
        }
    }

    /// Install a stand-in helper that reproduces the real helper's startup
    /// diagnostic (`fcode sandbox: <kind>` on stderr) whenever `--quiet` is
    /// missing, so tests can prove lifecycle hooks keep a clean stderr.
    #[cfg(unix)]
    fn install_bannering_sandbox_helper_script() -> SandboxHelperGuard {
        let guard = install_sandbox_helper_script();
        let helper = guard._dir.path().join("fcode-sandbox-helper.sh");
        std::fs::write(
            &helper,
            concat!(
                "#!/bin/sh\n",
                "quiet=0\n",
                "for arg in \"$@\"; do\n",
                "  if [ \"$arg\" = \"--quiet\" ]; then quiet=1; fi\n",
                "done\n",
                "while [ \"$#\" -gt 0 ]; do\n",
                "  if [ \"$1\" = \"--\" ]; then\n",
                "    shift\n",
                "    if [ \"$quiet\" -eq 0 ]; then\n",
                "      echo \"fcode sandbox: Landlock\" >&2\n",
                "    fi\n",
                "    exec /usr/bin/env -i ",
                "PATH=\"$PATH\" HOME=\"$HOME\" ",
                "FCODE_HOOK_EVENT=\"$FCODE_HOOK_EVENT\" ",
                "FCODE_HOOK_PLUGIN=\"$FCODE_HOOK_PLUGIN\" ",
                "FCODE_HOOK_NAME=\"$FCODE_HOOK_NAME\" \"$@\"\n",
                "  fi\n",
                "  shift\n",
                "done\n",
                "echo missing -- >&2\n",
                "exit 127\n",
            ),
        )
        .expect("rewrite helper with banner");
        guard
    }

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
        let _helper = install_sandbox_helper_script();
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
        let _helper = install_sandbox_helper_script();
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
        let _helper = install_sandbox_helper_script();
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
        let _helper = install_sandbox_helper_script();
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
    fn silent_failing_hook_reports_its_own_reason_not_the_sandbox_banner() {
        let _helper = install_bannering_sandbox_helper_script();
        // The command built for a lifecycle hook must silence the helper.
        let command =
            sandboxed_hook_command("sh", &[], Path::new(".")).expect("sandboxed hook command");
        let args = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(args.iter().any(|arg| arg == "--quiet"), "{args:?}");

        // A hook that exits non-zero without any output must report its own
        // exit reason, not a `fcode sandbox: <kind>` diagnostic.
        let report = run_lifecycle_hooks(
            &[target(
                "silent-fail",
                "prompt_sent",
                "observe",
                Some("sh"),
                &["-c", "exit 7"],
                None,
                &["hooks.lifecycle", "process"],
            )],
            "prompt_sent",
            &json!({}),
            Path::new("."),
        );
        assert_eq!(report.results[0].status, HookOutcomeKind::Failed);
        assert_eq!(report.results[0].exit_code, Some(7));
        assert_eq!(
            report.results[0].message.as_deref(),
            Some("hook exited with code 7"),
            "the helper banner must not replace the hook's own failure reason"
        );
        assert!(
            report.results[0].stderr.is_empty(),
            "captured stderr stays clean: {:?}",
            report.results[0].stderr
        );
    }

    #[test]
    fn join_writer_detaches_blocked_thread_after_deadline() {
        let handle = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(500));
        });
        let started = Instant::now();
        join_writer(handle);
        assert!(
            started.elapsed() < Duration::from_millis(350),
            "join_writer must not block on a stuck writer: {:?}",
            started.elapsed()
        );
    }

    #[cfg(unix)]
    #[test]
    fn hook_environment_is_isolated_to_safe_variables() {
        let _helper = install_sandbox_helper_script();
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

    #[cfg(unix)]
    #[test]
    fn background_descendant_is_killed_and_normal_exit_is_not_timed_out() {
        let _helper = install_sandbox_helper_script();
        let started = Instant::now();
        let report = run_lifecycle_hooks(
            &[target(
                "background",
                "session_start",
                "observe",
                Some("sh"),
                &["-c", "sleep 30 & echo $!; exit 0"],
                Some(5_000),
                &["hooks.lifecycle", "process"],
            )],
            "session_start",
            &json!({}),
            Path::new("."),
        );
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "normal exit with a background descendant stalled: {elapsed:?}"
        );
        assert_eq!(
            report.results[0].status,
            HookOutcomeKind::Ok,
            "{:?}",
            report.results[0]
        );
        assert_eq!(report.results[0].exit_code, Some(0));
        assert!(!report.results[0].blocked);
        let pid: u32 = report.results[0]
            .stdout
            .trim()
            .parse()
            .expect("background descendant pid");
        let deadline = Instant::now() + Duration::from_secs(2);
        while fcode_winjob::process_exists(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let alive = fcode_winjob::process_exists(pid);
        if alive {
            let _ = fcode_winjob::terminate_process(pid);
        }
        assert!(!alive, "background descendant {pid} survived hook teardown");
    }

    #[cfg(unix)]
    #[test]
    fn block_hook_exit_zero_does_not_block_compaction() {
        let _helper = install_sandbox_helper_script();
        let report = run_lifecycle_hooks(
            &[target(
                "guard",
                "before_compaction",
                "block",
                Some("sh"),
                &["-c", "exit 0"],
                None,
                &["hooks.lifecycle", "process"],
            )],
            "before_compaction",
            &json!({}),
            Path::new("."),
        );
        assert!(!report.blocked);
        assert!(!report.results[0].blocked);
        assert_eq!(report.results[0].status, HookOutcomeKind::Ok);
        assert_eq!(report.results[0].exit_code, Some(0));
        assert!(!report.has_errors());
    }

    #[cfg(unix)]
    #[test]
    fn blocked_hook_uses_configured_message_with_failure_details() {
        let _helper = install_sandbox_helper_script();
        let mut guard = target(
            "guard",
            "before_compaction",
            "block",
            Some("sh"),
            &["-c", "echo no-room >&2; exit 1"],
            None,
            &["hooks.lifecycle", "process"],
        );
        guard.hook.message = "stop compaction".to_string();
        let report = run_lifecycle_hooks(&[guard], "before_compaction", &json!({}), Path::new("."));
        assert!(report.blocked);
        let message = report.results[0].message.as_deref().expect("block message");
        assert!(
            message.contains("blocked before_compaction: stop compaction: no-room"),
            "{message}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn endless_output_is_stopped_promptly_as_output_exceeded() {
        let _helper = install_sandbox_helper_script();
        let started = Instant::now();
        let report = run_lifecycle_hooks(
            &[target(
                "endless",
                "before_compaction",
                "observe",
                Some("sh"),
                &["-c", "yes x"],
                Some(10_000),
                &["hooks.lifecycle", "process"],
            )],
            "before_compaction",
            &json!({}),
            Path::new("."),
        );
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "endless writer stalled until deadline: {elapsed:?}"
        );
        assert_eq!(report.results[0].status, HookOutcomeKind::OutputExceeded);
        assert!(report.results[0].stdout.len() <= MAX_HOOK_OUTPUT_BYTES);
        assert!(report.has_errors());
    }

    #[cfg(unix)]
    #[test]
    fn stderr_cap_is_enforced_per_stream() {
        let _helper = install_sandbox_helper_script();
        let report = run_lifecycle_hooks(
            &[target(
                "noisy-stderr",
                "after_compaction",
                "observe",
                Some("sh"),
                &["-c", "head -c 20000 /dev/zero | tr '\\0' x >&2"],
                None,
                &["hooks.lifecycle", "process"],
            )],
            "after_compaction",
            &json!({}),
            Path::new("."),
        );
        assert_eq!(report.results[0].status, HookOutcomeKind::OutputExceeded);
        assert!(report.results[0].stderr.len() <= MAX_HOOK_OUTPUT_BYTES);
        assert!(report.results[0].stdout.is_empty());
        assert!(
            report.results[0]
                .message
                .as_deref()
                .is_some_and(|message| message.contains("output exceeded"))
        );
    }

    #[test]
    fn bound_message_bounds_utf8_and_sanitizes_control_characters() {
        let long = "é".repeat(MAX_HOOK_MESSAGE_BYTES);
        let bounded = bound_message(&long);
        assert!(!bounded.is_empty());
        assert!(bounded.len() <= MAX_HOOK_MESSAGE_BYTES);
        assert!(bounded.chars().all(|ch| ch == 'é'));

        let dirty = bound_message("\u{1b}[31mboom\u{07}\nnext\r\u{9b}tail");
        assert!(dirty.contains("boom"));
        assert!(
            !dirty.chars().any(char::is_control),
            "control characters leaked: {dirty:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn hook_stderr_messages_are_sanitized_for_display() {
        let _helper = install_sandbox_helper_script();
        let report = run_lifecycle_hooks(
            &[target(
                "dirty-stderr",
                "subagent_end",
                "observe",
                Some("sh"),
                &["-c", "printf '\\033[31mboom\\007\\nnext' >&2; exit 1"],
                None,
                &["hooks.lifecycle", "process"],
            )],
            "subagent_end",
            &json!({}),
            Path::new("."),
        );
        let message = report.results[0]
            .message
            .as_deref()
            .expect("failure message");
        assert!(message.contains("boom"), "{message:?}");
        assert!(
            !message.chars().any(char::is_control),
            "control characters leaked into message: {message:?}"
        );
        for visible in report.visible_messages() {
            assert!(
                !visible.chars().any(char::is_control),
                "control characters leaked into visible message: {visible:?}"
            );
        }
    }

    #[test]
    fn internal_error_fails_closed_only_for_before_compaction() {
        let blocked = HookDispatchReport::internal_error(
            "before_compaction",
            "host",
            "dispatch",
            "dispatch panicked",
            true,
        );
        assert!(blocked.blocked);
        assert!(blocked.results[0].blocked);
        assert_eq!(blocked.results[0].status, HookOutcomeKind::Failed);
        assert!(
            blocked
                .block_message()
                .is_some_and(|message| message.contains("blocked before_compaction"))
        );

        let other_event = HookDispatchReport::internal_error(
            "prompt_sent",
            "host",
            "dispatch",
            "dispatch panicked",
            true,
        );
        assert!(!other_event.blocked);
        assert!(!other_event.results[0].blocked);

        let not_fail_closed = HookDispatchReport::internal_error(
            "before_compaction",
            "host",
            "dispatch",
            "dispatch panicked",
            false,
        );
        assert!(!not_fail_closed.blocked);
    }

    #[test]
    fn missing_sandbox_helper_fails_closed_before_spawn() {
        let guard = sandbox_helper_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *test_sandbox_helper_override()
            .lock()
            .unwrap_or_else(|e| e.into_inner()) =
            Some(std::path::PathBuf::from("<missing-sandbox-helper>"));
        let report = run_lifecycle_hooks(
            &[target(
                "needs-helper",
                "prompt_sent",
                "observe",
                Some("sh"),
                &["-c", "echo should-not-run"],
                None,
                &["hooks.lifecycle", "process"],
            )],
            "prompt_sent",
            &json!({}),
            Path::new("."),
        );
        *test_sandbox_helper_override()
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        drop(guard);

        assert_eq!(report.results.len(), 1);
        let result = &report.results[0];
        assert_eq!(result.status, HookOutcomeKind::Failed);
        assert!(!result.ok);
        assert!(
            result
                .message
                .as_deref()
                .is_some_and(|message| message.contains("sandbox helper is not available")),
            "unexpected message: {:?}",
            result.message
        );
    }

    /// Resolve an installed `setsid(1)` for the escaped-descendant fixture.
    ///
    /// Stock macOS ships no `setsid`, so the fixture skips explicitly there
    /// instead of failing on a command the host does not provide.
    #[cfg(unix)]
    fn installed_setsid() -> Option<std::path::PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).find_map(|dir| {
            let candidate = dir.join("setsid");
            let metadata = candidate.metadata().ok()?;
            (metadata.is_file() && metadata.permissions().mode() & 0o111 != 0).then_some(candidate)
        })
    }

    #[cfg(unix)]
    #[test]
    fn escaped_descendant_holding_stdout_open_is_not_reported_as_ok() {
        let Some(setsid) = installed_setsid() else {
            eprintln!(
                "skipping: no `setsid` on PATH; the escaped-descendant fixture \
                 needs setsid(2) to detach a descendant from the hook group"
            );
            return;
        };
        let _helper = install_sandbox_helper_script();
        let dir = tempfile::tempdir().expect("tempdir");
        let marker = dir.path().join("descendant.started");
        // The detached descendant inherits stdout and writes the marker; the
        // leader exits successfully only after the marker proves the
        // descendant runs, so a broken fixture fails instead of passing on
        // timing alone.
        let script = format!(
            "{setsid} sh -c 'printf started > \"$1\"; sleep 5' fixture \"{marker}\" \
             </dev/null 2>/dev/null & \
             attempt=0; \
             while [ \"$attempt\" -lt 40 ]; do \
               if [ -e \"{marker}\" ]; then exit 0; fi; \
               sleep 0.05; attempt=$((attempt + 1)); \
             done; \
             exit 9",
            setsid = setsid.display(),
            marker = marker.display(),
        );
        let report = run_lifecycle_hooks(
            &[LifecycleHookTarget {
                plugin: "demo".to_string(),
                hook: PluginHookDef {
                    name: "escaped-stdout".to_string(),
                    event: "after_compaction".to_string(),
                    action: "observe".to_string(),
                    message: String::new(),
                    executable: Some("sh".to_string()),
                    args: vec![
                        "-c".to_string(),
                        // Leader exits normally while an escaped descendant
                        // keeps the stdout pipe open, so output collection
                        // cannot complete. Keep stdout inherited; detach into
                        // a new session so the process-group kill cannot reap
                        // it.
                        script,
                    ],
                    timeout_ms: Some(5_000),
                },
                capabilities: vec!["hooks.lifecycle".to_string(), "process".to_string()],
            }],
            "after_compaction",
            &json!({}),
            dir.path(),
        );

        assert_eq!(report.results.len(), 1);
        let result = &report.results[0];
        assert!(
            !result.ok,
            "incomplete stdout must not be reported as ok: {result:?}"
        );
        // The leader must have exited cleanly: only the descendant holding
        // the pipe may turn that into a timeout, never a fixture failure.
        assert_eq!(
            result.exit_code,
            Some(0),
            "the leader must exit 0 while the descendant holds stdout: {result:?}"
        );
        assert_eq!(
            result.status,
            HookOutcomeKind::TimedOut,
            "unexpected status: {:?}",
            result.status
        );
    }
}
