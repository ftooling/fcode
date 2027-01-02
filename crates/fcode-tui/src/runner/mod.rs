// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! `fcode-tui` live Ratatui client.

mod keys;
mod slash;

use keys::handle_key;

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use crossterm::cursor::Hide;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use fcode_tui::client;
use fcode_tui::{AppState, DaemonClient, Message, Mode, Role, SelectionScope, UiEvent};
use ratatui::Terminal;
use ratatui::TerminalOptions;
use ratatui::Viewport;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use serde_json::Value;

const HELP: &str = "\
fcode-tui: live Ratatui client

USAGE:
    fcode-tui [OPTIONS]

OPTIONS:
    --daemon <URL>    Daemon base URL (default: FCODE_DAEMON_URL or profile port)
    --profile <NAME>  Runtime profile: dev, rc, or stable
    --session <ID>    Resume a session
    --resume <ID>     Alias for --session <ID>
    --model <ROUTE>   Model for a new session
    --cwd <PATH>      Workspace for a new session
    --inline          Use the compact inline viewport instead of the full screen
    --version         Print the version
    -h, --help        Print this help
";

/// Zero default bias: no vendor model is hard-coded. The first ready route
/// reported by the daemon is resolved at startup (see [`first_ready_route`]);
/// `--model` / `FCODE_MODEL` still win.
const DEFAULT_MODEL: &str = "";

/// Monotonic sequence assigned to status pill refresh requests.
static STATUS_PILLS_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_status_pills_seq() -> u64 {
    STATUS_PILLS_SEQ.fetch_add(1, Ordering::Relaxed)
}

struct Options {
    daemon: String,
    session: Option<String>,
    model: String,
    cwd: PathBuf,
    inline: bool,
}

pub fn main_entry() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fcode-tui: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn parse_options(mut raw_args: Vec<String>) -> Result<Option<Options>, String> {
    if let Some(profile) = fcode_protocol::profile::take_profile_flag(&mut raw_args)? {
        fcode_protocol::profile::set_active_profile(profile);
    }
    let mut daemon = fcode_protocol::profile::default_daemon_url();
    let mut session = None;
    let mut model = std::env::var("FCODE_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string());
    let mut cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut inline = false;
    let mut args = raw_args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--daemon" => daemon = args.next().ok_or("--daemon requires a URL")?,
            "--session" | "--resume" => {
                session = Some(args.next().ok_or("--session requires an id")?)
            }
            "--model" => model = args.next().ok_or("--model requires a route")?,
            "--cwd" => cwd = PathBuf::from(args.next().ok_or("--cwd requires a path")?),
            "--inline" => inline = true,
            "--version" => {
                println!(
                    "fcode-tui {} (commit {})",
                    fcode_protocol::PROTOCOL_VERSION,
                    fcode_protocol::BUILD_COMMIT
                );
                return Ok(None);
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            other => return Err(format!("unknown argument `{other}`; try --help")),
        }
    }
    Ok(Some(Options {
        daemon,
        session,
        model,
        cwd,
        inline,
    }))
}

fn run() -> Result<(), String> {
    let Some(options) = parse_options(std::env::args().skip(1).collect())? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    let client = DaemonClient::new(options.daemon.clone())?;
    runtime.block_on(client.health()).map_err(|error| {
        format!(
            "daemon offline at {} ({error}); start it with `fcode daemon`",
            options.daemon
        )
    })?;
    let cwd = dunce::canonicalize(&options.cwd).map_err(|error| {
        format!(
            "cwd {}: {error}",
            fcode_protocol::normalize_display_path(&options.cwd.display().to_string())
        )
    })?;
    let session = options.session;
    let mut state = AppState {
        workspace: cwd.display().to_string(),
        branch: detect_branch(&cwd),
        model: options.model,
        session: session.clone(),
        session_status: if session.is_some() {
            "loading".to_string()
        } else {
            "draft".to_string()
        },
        status: if session.is_some() {
            "connected · Ctrl+P palette · / commands · Tab swarm".to_string()
        } else {
            "draft workspace · a session is created on the first message".to_string()
        },
        fullscreen: !options.inline,
        animation: fcode_tui::app::animation::AnimationState::default(),
        ..AppState::default()
    };
    if let Ok(value) = runtime.block_on(client.environments()) {
        state.environments = value
            .as_array()
            .into_iter()
            .flatten()
            .map(|env| {
                let id = env["id"].as_str().unwrap_or("").to_string();
                let name = env["name"].as_str().unwrap_or(&id);
                let kind = env["kind"].as_str().unwrap_or("local");
                let host = env["host"].as_str().unwrap_or("");
                let detail = if host.is_empty() {
                    format!("{kind} · {name}")
                } else {
                    format!("{kind} · {name} · {host}")
                };
                fcode_tui::app::EnvRow {
                    active: id == "local",
                    name: id,
                    detail,
                }
            })
            .collect();
    }
    if let Ok(active) = runtime.block_on(client.active_environment())
        && let Some(id) = active["id"].as_str()
    {
        state.active_environment = id.to_string();
        for row in &mut state.environments {
            row.active = row.name == state.active_environment;
        }
        let lower = state.active_environment.to_ascii_lowercase();
        state.remote_cd = lower.starts_with("wsl:")
            || lower.starts_with("wsl://")
            || lower.starts_with("ssh:")
            || lower.starts_with("ssh://");
    }
    if state.model.trim().is_empty() {
        match runtime.block_on(client.models()) {
            Ok(value) => match first_ready_route(&value) {
                Some(route) => state.model = route,
                None => {
                    state.push_system(
                        "no provider is ready · run `/connect` or `fcode providers connect <id>` \
to connect one, then run `fcode doctor` if checks still fail (or pass `--model <provider/model>`)",
                    );
                    state.set_status("no model configured · /connect · fcode doctor");
                }
            },
            Err(error) => state.set_status(format!("model lookup failed: {error}")),
        }
    }
    let active_session = Arc::new(Mutex::new(session));
    let generation = Arc::new(AtomicU64::new(0));
    // Bounded to 64 frames: a stalled UI coalesces snapshots instead of
    // growing memory without bound.
    let (tx, rx) = mpsc::sync_channel::<UiEvent>(64);
    runtime.spawn(client::poll_loop(
        client.clone(),
        Arc::clone(&active_session),
        Arc::clone(&generation),
        tx.clone(),
    ));
    {
        let client = client.clone();
        let tx = tx.clone();
        let active_session = Arc::clone(&active_session);
        let generation = state.selection_generation;
        runtime.spawn(async move {
            if let Ok(value) = client.verticals().await {
                let _ = tx.send(UiEvent::Verticals(value));
            }
            let selected = active_session.lock().ok().and_then(|guard| guard.clone());
            if let Some(session) = selected
                && let Ok(value) = client.session_vertical(&session).await
            {
                let scope = SelectionScope::new(Some(session), generation);
                let _ = tx.send(UiEvent::SessionVertical { scope, value });
            }
        });
    }

    let mut fullscreen = !options.inline;
    let mut quit = false;
    while !quit {
        let _guard = TerminalGuard::new(fullscreen)?;
        let terminal = open_terminal(fullscreen)?;
        match event_loop(
            terminal,
            &mut state,
            &rx,
            &runtime,
            &client,
            &tx,
            &active_session,
            &generation,
        )? {
            Control::Quit => quit = true,
            Control::ToggleViewport => fullscreen = !fullscreen,
        }
    }
    Ok(())
}

pub(super) enum Control {
    Quit,
    ToggleViewport,
}

struct TerminalGuard {
    fullscreen: bool,
}

impl TerminalGuard {
    fn new(fullscreen: bool) -> Result<Self, String> {
        enable_raw_mode().map_err(|error| error.to_string())?;
        let guard = Self { fullscreen };
        let mut stdout = std::io::stdout();
        if fullscreen {
            execute!(stdout, EnterAlternateScreen).map_err(|error| error.to_string())?;
        }
        execute!(stdout, Hide).map_err(|error| error.to_string())?;
        Ok(guard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut out = std::io::stdout();
        let _ = write!(out, "\x1b[?2026l");
        if self.fullscreen {
            let _ = execute!(out, LeaveAlternateScreen);
        }
        let _ = execute!(out, crossterm::cursor::Show);
        let _ = out.flush();
        let _ = disable_raw_mode();
    }
}

fn open_terminal(fullscreen: bool) -> Result<Terminal<CrosstermBackend<std::io::Stdout>>, String> {
    let stdout = std::io::stdout();
    if fullscreen {
        Terminal::new(CrosstermBackend::new(stdout)).map_err(|error| error.to_string())
    } else {
        Terminal::with_options(
            CrosstermBackend::new(stdout),
            TerminalOptions {
                viewport: Viewport::Inline(34),
            },
        )
        .map_err(|error| error.to_string())
    }
}

struct SynchronizedFrame<W: Write> {
    out: W,
}

impl<W: Write> SynchronizedFrame<W> {
    fn begin(mut out: W) -> std::io::Result<Self> {
        out.write_all(b"\x1b[?2026h")?;
        out.flush()?;
        Ok(Self { out })
    }
}

impl<W: Write> Drop for SynchronizedFrame<W> {
    fn drop(&mut self) {
        let _ = self.out.write_all(b"\x1b[?2026l");
        let _ = self.out.flush();
    }
}

#[allow(clippy::too_many_arguments)]
fn event_loop(
    mut terminal: Terminal<CrosstermBackend<std::io::Stdout>>,
    state: &mut AppState,
    rx: &mpsc::Receiver<UiEvent>,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    active_session: &Arc<Mutex<Option<String>>>,
    generation: &Arc<AtomicU64>,
) -> Result<Control, String> {
    loop {
        state.tick_animation();
        {
            let _sync = SynchronizedFrame::begin(std::io::stdout()).map_err(|e| e.to_string())?;
            terminal
                .draw(|frame| {
                    let area = frame.area();
                    state.render(
                        Rect::new(area.x, area.y, area.width, area.height),
                        frame.buffer_mut(),
                    );
                })
                .map_err(|error| error.to_string())?;
        }
        while let Ok(event) = rx.try_recv() {
            if let UiEvent::PromptReady { text } = event {
                if state.pending {
                    let position = state.queue_followup(text);
                    state.set_status(format!(
                        "queued follow-up #{position} · /steer to send now · /queue clear to drop"
                    ));
                } else {
                    submit_text(state, runtime, client, tx, active_session, text);
                }
                generation.store(state.selection_generation, Ordering::SeqCst);
                continue;
            }
            let turn_completed = matches!(&event, UiEvent::PromptDone { ok: true, .. });
            let previous_vertical = state.active_vertical_id.clone();
            apply_ui_event(state, event, active_session);
            if let Some(refresh) =
                vertical_refresh_for_event(state, previous_vertical.as_deref(), turn_completed)
                && let Some(vertical_id) = state.active_vertical_id.clone()
            {
                let client = client.clone();
                let tx = tx.clone();
                let cwd = state.workspace.clone();
                let scope = SelectionScope::new(state.session.clone(), state.selection_generation);
                let status_pills_seq = next_status_pills_seq();
                runtime.spawn(async move {
                    match refresh {
                        VerticalRefresh::Pack => {
                            refresh_vertical_pack(
                                &client,
                                &tx,
                                &scope,
                                &vertical_id,
                                &cwd,
                                status_pills_seq,
                            )
                            .await;
                        }
                        VerticalRefresh::Pills => {
                            refresh_vertical_pills(
                                &client,
                                &tx,
                                &scope,
                                &vertical_id,
                                &cwd,
                                status_pills_seq,
                            )
                            .await;
                        }
                    }
                });
            }
            // Drain follow-ups only after a turn completes normally. A user
            // cancellation (Esc) leaves queued prompts intact, matching Zed's
            // queue semantics; `/steer` submits explicitly.
            if turn_completed
                && !state.pending
                && !state.queue.is_empty()
                && let Some(next) = state.take_queued()
            {
                submit_text(state, runtime, client, tx, active_session, next);
            }
            generation.store(state.selection_generation, Ordering::SeqCst);
        }
        if event::poll(Duration::from_millis(80)).map_err(|error| error.to_string())? {
            match event::read().map_err(|error| error.to_string())? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    if let Some(control) =
                        handle_key(key, state, runtime, client, tx, active_session)?
                    {
                        return Ok(control);
                    }
                    generation.store(state.selection_generation, Ordering::SeqCst);
                }
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VerticalRefresh {
    Pack,
    Pills,
}

fn active_pack_declares_refresh(state: &AppState, trigger: &str) -> bool {
    let Some(vertical_id) = state.active_vertical_id.as_deref() else {
        return false;
    };
    state
        .vertical_packs
        .iter()
        .find(|pack| pack["id"].as_str() == Some(vertical_id))
        .and_then(|pack| pack["status_pills"].as_array())
        .is_some_and(|pills| {
            pills
                .iter()
                .any(|pill| pill["refresh_on"].as_str() == Some(trigger))
        })
}

fn vertical_refresh_for_event(
    state: &AppState,
    previous_vertical: Option<&str>,
    turn_completed: bool,
) -> Option<VerticalRefresh> {
    let current = state.active_vertical_id.as_deref()?;
    if previous_vertical != Some(current) {
        return Some(VerticalRefresh::Pack);
    }
    if turn_completed && active_pack_declares_refresh(state, "turn_end") {
        return Some(VerticalRefresh::Pills);
    }
    None
}

fn apply_session_vertical(state: &mut AppState, value: &Value) {
    let pack = &value["vertical"];
    let mode = &value["mode"];
    let next_id = pack["id"].as_str().map(str::to_string);
    if next_id != state.active_vertical_id {
        state.clear_vertical_extensions();
    }
    state.active_vertical = pack["display_name"]
        .as_str()
        .map(str::to_string)
        .or_else(|| next_id.clone());
    state.active_vertical_id = next_id;
    state.active_vertical_accent = pack["accent_hex"].as_str().map(str::to_string);
    state.active_mode = mode["id"].as_str().map(str::to_string);
    if state.active_vertical_id.is_none() {
        state.clear_vertical_extensions();
    }
    if let Some(permission) = value["permission_mode"].as_str() {
        state.permission_mode = permission.to_string();
    }
}

pub(super) fn apply_ui_event(
    state: &mut AppState,
    event: UiEvent,
    active_session: &Arc<Mutex<Option<String>>>,
) {
    match event {
        UiEvent::AssistantDelta {
            session,
            generation,
            turn_id,
            text,
            reasoning,
        } => {
            if state.selection_generation == generation
                && state.session.as_deref() == Some(session.as_str())
            {
                state.apply_assistant_delta(turn_id.as_deref(), &text, reasoning.as_deref());
            }
        }
        UiEvent::Snapshot(snapshot) => {
            if snapshot.generation != state.selection_generation {
                return;
            }
            if let Some(session_id) = &snapshot.session_id
                && state.session.as_deref() != Some(session_id.as_str())
            {
                return;
            }
            state.apply_providers(&snapshot.providers);
            state.apply_models(&snapshot.models);
            state.apply_sessions(&snapshot.sessions);
            state.apply_session_events(&snapshot.events);
            if let Some(mode) = &snapshot.permission {
                state.permission_mode = mode.clone();
            }
            if let Some(session) = &snapshot.session {
                state.apply_summary(&session["summary"]);
                if state.session_status == "active" {
                    state.pending = true;
                }
            }
            if let Some(view) = &snapshot.session_mcp {
                state.session_mcp = Some(view.clone());
            }
            if let Some(swarm) = &snapshot.swarm {
                state.apply_swarm(swarm);
            }
            if let Some(view) = &snapshot.session_vertical {
                apply_session_vertical(state, view);
            }
        }
        UiEvent::PromptDone {
            ok,
            paused,
            cancelled,
            verification_failed,
            session,
            message,
        } => {
            if state.session.as_deref() == Some(session.as_str()) {
                state.pending = false;
                state.local_pending = false;
                // The provisional stream is owned by durable events alone.
                // A prompt response can arrive before the poller applied the
                // journal: for a paused or cancelled turn (both journal an
                // assistant message that must consume the bubble, not be
                // duplicated by it) and even for a request the daemon
                // rejected with 409 while another client streams a turn that
                // this client must not finalize. Closing here orphaned or
                // duplicated text that the journal still delivers.
                state.session_status = "idle".to_string();
                if ok {
                    state.last_prompt_error = None;
                    state.set_status("turn completed");
                } else if paused {
                    state.last_prompt_error = None;
                    state.set_status("paused at step limit · /continue to resume");
                } else if cancelled {
                    // A cancellation is an outcome, not a failure. The durable
                    // turn_cancelled event renders the transcript note; adding
                    // an error bubble here would show the same stop twice and
                    // label it a failure.
                    state.last_prompt_error = None;
                    state.set_status("turn cancelled");
                } else if verification_failed {
                    // The retry cap was reached with checks still failing. The
                    // answer is already journaled as the assistant message and
                    // the durable verification_completed event plus the badge
                    // carry the failure. Pushing the answer as an error bubble
                    // would repeat it and say nothing about the checks.
                    state.last_prompt_error = None;
                    state.set_status("verification failed");
                } else {
                    // Spend-cap failures cross the IPC boundary as the stable
                    // English core message; render the localized status here.
                    let shown = fcode_tui::i18n::localize_spend_cap(state.locale, &message)
                        .unwrap_or_else(|| message.clone());
                    let already_shown = state
                        .messages
                        .last()
                        .is_some_and(|last| last.role == Role::Error && last.text == shown);
                    if !already_shown {
                        state.push_error(shown.clone());
                        // The durable Error event arrives after this response
                        // and must not repeat the note; the durable path
                        // consumes it. When the durable note came first there
                        // is nothing left to suppress.
                        state.last_prompt_error = Some(shown.clone());
                    }
                    if shown == message {
                        state.set_status("turn failed");
                    } else {
                        state.set_status(shown);
                    }
                }
            }
        }
        UiEvent::ActionDone { message, session } => {
            state.set_status(message);
            if let Some(session) = session {
                state.switch_session(session.clone());
                if let Ok(mut active) = active_session.lock() {
                    *active = Some(session);
                }
            }
        }
        UiEvent::HookNotices { session, notices } => {
            if state.session.as_deref() != Some(session.as_str()) {
                return;
            }
            for notice in &notices {
                state.push_system(notice.clone());
            }
            if !notices.is_empty() {
                state.set_status(format!("{} hook notice(s)", notices.len()));
            }
        }
        UiEvent::CompactDone {
            session,
            generation,
            dropped,
            retained,
            result,
        } => {
            if state.selection_generation != generation
                || state.session.as_deref() != Some(session.as_str())
            {
                return;
            }
            match result {
                Ok(notices) => {
                    // Anchor the removal to the transcript the request saw:
                    // `dropped + retained` was its message count when the
                    // request started, and appends only ever extend the tail.
                    // A shorter live transcript means `/clear` or a newer
                    // compaction already replaced it, so this result is stale
                    // and the live transcript is kept. Otherwise remove only
                    // the captured eligible prefix and keep every message
                    // that arrived while the request was in flight.
                    let captured = dropped + retained;
                    if state.messages.len() < captured {
                        state.set_status("transcript changed during compaction; result ignored");
                    } else {
                        if dropped > 0 {
                            state.messages.drain(..dropped);
                            state.messages.insert(
                                0,
                                Message {
                                    role: Role::System,
                                    text: format!(
                                        "compacted {dropped} local message(s); journal retained"
                                    ),
                                    reasoning: None,
                                    reasoning_open: false,
                                    tools: Vec::new(),
                                    model: None,
                                    usage: None,
                                },
                            );
                            state.follow = true;
                        }
                        for notice in &notices {
                            state.push_system(notice.clone());
                        }
                        if notices.is_empty() {
                            state.set_status("local transcript compacted");
                        } else {
                            state.set_status(format!(
                                "local transcript compacted · {} hook notice(s)",
                                notices.len()
                            ));
                        }
                    }
                }
                Err(error) => {
                    state.set_status(format!("compaction blocked: {error}"));
                }
            }
        }
        UiEvent::Memory(rows) => {
            state.memory = rows;
            state.open_mode(Mode::Memory);
        }
        UiEvent::Automations(rows) => {
            state.automations_rows = rows;
            state.open_mode(Mode::Automations);
        }
        UiEvent::ProvidersManage(rows) => {
            state.providers_rows = rows;
            state.open_mode(Mode::Providers);
        }
        UiEvent::Plugins(rows) => {
            state.plugins_rows = rows;
            state.open_mode(Mode::Plugins);
        }
        UiEvent::Panels {
            rows,
            scope,
            vertical,
        } => {
            if scope.matches(state.session.as_deref(), state.selection_generation)
                && state.active_vertical_id == vertical
            {
                state.panels_rows = rows;
                state.open_mode(Mode::Panels);
                state.set_status("panels · Esc closes · Up/Down scroll");
            }
        }
        UiEvent::Notes(value) => {
            state.notes = value["notes"].as_array().cloned().unwrap_or_default();
            let rows = state
                .notes
                .iter()
                .map(|note| {
                    let title = note["title"].as_str().unwrap_or("");
                    let created = note["created_at"].as_str().unwrap_or("");
                    let id = note["id"].as_str().unwrap_or("");
                    let body = note["body"].as_str().unwrap_or("");
                    if body.is_empty() {
                        format!("{title}  [{created}]  id={id}")
                    } else {
                        format!(
                            "{title}  [{created}]  id={id}\n  {}",
                            body.replace('\n', " ")
                        )
                    }
                })
                .collect::<Vec<_>>();
            state.notes_rows = if rows.is_empty() {
                vec!["no notes for this session · /note <title>".to_string()]
            } else {
                rows
            };
            state.open_mode(Mode::Notes);
            state.set_status("session notes · Esc closes · Up/Down scroll · /note adds");
        }
        UiEvent::Verticals(value) => {
            state.vertical_packs = value["vertical_packs"]
                .as_array()
                .cloned()
                .unwrap_or_default();
        }
        UiEvent::SessionVertical { scope, value } => {
            if scope.matches(state.session.as_deref(), state.selection_generation) {
                apply_session_vertical(state, &value);
            }
        }
        UiEvent::StatusPills {
            scope,
            vertical,
            status_pills_seq,
            value,
        } => {
            if scope.matches(state.session.as_deref(), state.selection_generation)
                && state.active_vertical_id.as_deref() == Some(vertical.as_str())
                && status_pills_seq > state.status_pills_seq
            {
                state.status_pills_seq = status_pills_seq;
                state.apply_status_pills_payload(&value);
            }
        }
        UiEvent::PackSettings {
            scope,
            vertical,
            value,
        } => {
            if scope.matches(state.session.as_deref(), state.selection_generation)
                && state.active_vertical_id.as_deref() == Some(vertical.as_str())
            {
                state.apply_pack_settings_payload(&value);
            }
        }
        UiEvent::Skills(rows) => {
            state.skills_rows = rows;
            state.open_mode(Mode::Skills);
        }
        UiEvent::Usage(rows) => {
            state.usage_rows = rows;
            state.open_mode(Mode::Usage);
        }
        UiEvent::Files(files) => {
            state.mention_files = files;
            state.mention_loading = false;
        }
        UiEvent::PromptReady { .. } => {}
        UiEvent::Renamed { title } => {
            state.title = title.clone();
            if let Some(session) = state.session.as_deref()
                && let Some(row) = state.sessions.iter_mut().find(|row| row.id == session)
            {
                row.title = title.clone();
            }
            state.set_status(format!("renamed · {title}"));
        }
        UiEvent::Error(error) => state.set_status(error),
    }
}

/// Refresh status pills for one active vertical.
pub(super) async fn refresh_vertical_pills(
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    scope: &SelectionScope,
    vertical_id: &str,
    cwd: &str,
    status_pills_seq: u64,
) {
    if let Ok(value) = client.pack_status_pills(vertical_id, cwd).await {
        let _ = tx.send(UiEvent::StatusPills {
            scope: scope.clone(),
            vertical: vertical_id.to_string(),
            status_pills_seq,
            value,
        });
    }
}

/// Refresh status pills and pack-scoped settings for one active vertical.
pub(super) async fn refresh_vertical_pack(
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    scope: &SelectionScope,
    vertical_id: &str,
    cwd: &str,
    status_pills_seq: u64,
) {
    refresh_vertical_pills(client, tx, scope, vertical_id, cwd, status_pills_seq).await;
    if let Ok(value) = client.pack_settings(vertical_id).await {
        let _ = tx.send(UiEvent::PackSettings {
            scope: scope.clone(),
            vertical: vertical_id.to_string(),
            value,
        });
    }
}

pub(super) fn start_draft_session(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    active_session: &Arc<Mutex<Option<String>>>,
) {
    let previous = state.session.clone();
    let was_pending = state.pending;
    state.start_draft();
    state.close_mode();
    if let Ok(mut active) = active_session.lock() {
        *active = None;
    }
    if was_pending && let Some(session) = previous {
        runtime.spawn(client::cancel_turn(client.clone(), session, tx.clone()));
    }
}

pub(super) fn ensure_live_session(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    active_session: &Arc<Mutex<Option<String>>>,
) -> Result<Option<String>, String> {
    if let Some(session) = state.session.clone() {
        return Ok(Some(session));
    }
    if state.model.trim().is_empty() {
        if let Ok(value) = runtime.block_on(client.models())
            && let Some(route) = first_ready_route(&value)
        {
            state.model = route;
        }
        if state.model.trim().is_empty() {
            return Err(
                "no model configured · run `/connect` or `fcode providers connect <id>`, check `fcode doctor`, or set FCODE_MODEL"
                    .to_string(),
            );
        }
    }
    let environment = if state.active_environment.trim().is_empty() {
        "local"
    } else {
        state.active_environment.trim()
    };
    let route = client::model_with_effort(&state.model, &state.reasoning_effort);
    let (created, notices) = runtime.block_on(client.ensure_session_with_environment(
        &state.workspace,
        &route,
        "",
        &state.permission_mode,
        state.session.as_deref(),
        Some(environment),
    ))?;
    let session = created.ok_or("daemon did not return a session id")?;
    // Append the notices after `switch_session`: switching from no session
    // clears the transcript (see `AppState::switch_session`), so notices
    // pushed before it would be discarded. This mirrors the workspace-open
    // path in `keys.rs`.
    state.switch_session(session.clone());
    for notice in &notices {
        state.push_system(notice.clone());
    }
    if let Ok(mut active) = active_session.lock() {
        *active = Some(session.clone());
    }
    state.set_status("session created · sending the first message");
    Ok(Some(session))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn submit_text(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    active_session: &Arc<Mutex<Option<String>>>,
    prompt: String,
) {
    let session = match ensure_live_session(state, runtime, client, active_session) {
        Ok(Some(session)) => session,
        Ok(None) => return,
        Err(error) => {
            state.set_status(format!("session failed: {error}"));
            return;
        }
    };
    state.pending = true;
    state.local_pending = true;
    state.last_prompt_error = None;
    state.set_status("agent is working");
    runtime.spawn(client::submit_prompt(
        client.clone(),
        session,
        prompt,
        tx.clone(),
    ));
}

/// First ready chat `provider/model` route in a daemon `/api/v1/models`
/// payload. Image-only routes are skipped; readiness is the daemon's own
/// credential view, so the TUI never guesses a vendor default.
pub(super) fn first_ready_route(value: &Value) -> Option<String> {
    value["models"]
        .as_array()?
        .iter()
        .filter(|entry| {
            entry["ready"].as_bool().unwrap_or(false)
                && entry["capability"].as_str() != Some("image")
        })
        .find_map(|entry| entry["route"].as_str())
        .map(str::to_string)
}

pub(super) fn mcp_rows() -> Vec<String> {
    let mut rows = fcode_mcp::Preset::all()
        .iter()
        .map(|preset| {
            format!(
                "{:<20} on      native  {}",
                preset.as_str(),
                preset.description()
            )
        })
        .collect::<Vec<_>>();
    let path = data_dir().join("mcp.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return rows;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        rows.push("mcp.json is corrupt".to_string());
        return rows;
    };
    rows.extend(
        value["servers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|server| {
                format!(
                    "{}  {}  {:<7}  {}",
                    server["name"].as_str().unwrap_or(""),
                    if server["enabled"].as_bool().unwrap_or(false) {
                        "on"
                    } else {
                        "off"
                    },
                    server["scope"].as_str().unwrap_or("global"),
                    server["command"].as_str().unwrap_or("")
                )
            }),
    );
    rows
}

/// fcode data directory: the single resolver from `fcode-protocol` shared by
/// every surface (issue #114).
pub(super) fn data_dir() -> PathBuf {
    fcode_protocol::paths::data_dir()
}

pub(super) fn detect_branch(cwd: &std::path::Path) -> String {
    let dot_git = cwd.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else if let Ok(text) = std::fs::read_to_string(&dot_git) {
        text.trim()
            .strip_prefix("gitdir:")
            .map(|path| cwd.join(path.trim()))
            .unwrap_or(dot_git)
    } else {
        return "not a git repo".to_string();
    };
    std::fs::read_to_string(git_dir.join("HEAD"))
        .ok()
        .and_then(|head| {
            head.trim()
                .strip_prefix("ref: refs/heads/")
                .map(str::to_string)
        })
        .unwrap_or_else(|| "detached".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_model_carries_no_vendor_bias() {
        assert!(DEFAULT_MODEL.is_empty());
    }

    #[test]
    fn tui_shares_the_unified_data_folder() {
        // Issue #114: the TUI must see the same journal folder as the daemon
        // and the CLI; only the one shared resolver may answer for it.
        assert_eq!(data_dir(), fcode_protocol::paths::data_dir());
    }

    #[test]
    fn first_ready_route_skips_unready_and_image_models() {
        let value = serde_json::json!({"models": [
            {"route": "acme/gpt-vision", "capability": "image", "ready": true},
            {"route": "beta/not-ready", "capability": "chat", "ready": false},
            {"route": "beta/chat-model", "capability": "chat", "ready": true},
        ]});
        assert_eq!(
            first_ready_route(&value).as_deref(),
            Some("beta/chat-model")
        );
        assert_eq!(
            first_ready_route(&serde_json::json!({"models": []})),
            None,
            "no ready route resolves to nothing rather than a guessed vendor"
        );
    }

    #[test]
    fn snapshot_carries_live_session_mcp_view() {
        let mut state = AppState {
            session: Some("019b0000-0000-7000-8000-000000000001".into()),
            ..Default::default()
        };
        let snapshot = client::PollSnapshot {
            session_id: Some("019b0000-0000-7000-8000-000000000001".into()),
            session_mcp: Some(serde_json::json!({
                "servers": [{
                    "name": "files",
                    "transport": "stdio",
                    "trusted": true,
                    "tools": ["read"],
                    "namespaced_tools": ["mcp__files__read"]
                }],
                "tool_count": 1
            })),
            ..Default::default()
        };
        apply_ui_event(
            &mut state,
            UiEvent::Snapshot(Box::new(snapshot)),
            &Arc::new(Mutex::new(Some(
                "019b0000-0000-7000-8000-000000000001".into(),
            ))),
        );
        assert_eq!(
            state
                .session_mcp
                .as_ref()
                .and_then(|view| view["tool_count"].as_u64()),
            Some(1)
        );
        let transient = client::PollSnapshot {
            session_id: Some("019b0000-0000-7000-8000-000000000001".into()),
            session_mcp: None,
            ..Default::default()
        };
        apply_ui_event(
            &mut state,
            UiEvent::Snapshot(Box::new(transient)),
            &Arc::new(Mutex::new(Some(
                "019b0000-0000-7000-8000-000000000001".into(),
            ))),
        );
        assert_eq!(
            state
                .session_mcp
                .as_ref()
                .and_then(|view| view["tool_count"].as_u64()),
            Some(1),
            "transient poll failure must not clear the live MCP view"
        );
    }

    #[test]
    fn snapshot_applies_the_selected_sessions_vertical_ownership() {
        let mut state = AppState {
            session: Some("session-b".into()),
            selection_generation: 4,
            ..Default::default()
        };
        let snapshot = client::PollSnapshot {
            session_id: Some("session-b".into()),
            generation: 4,
            session_vertical: Some(serde_json::json!({
                "vertical": {
                    "id": "pack-b",
                    "display_name": "Pack B",
                    "accent_hex": "#30A46C"
                },
                "mode": {"id": "review"},
                "permission_mode": "plan"
            })),
            ..Default::default()
        };
        apply_ui_event(
            &mut state,
            UiEvent::Snapshot(Box::new(snapshot)),
            &Arc::new(Mutex::new(Some("session-b".into()))),
        );
        assert_eq!(state.active_vertical_id.as_deref(), Some("pack-b"));
        assert_eq!(state.active_vertical.as_deref(), Some("Pack B"));
        assert_eq!(state.active_vertical_accent.as_deref(), Some("#30A46C"));
        assert_eq!(state.active_mode.as_deref(), Some("review"));
        assert_eq!(state.permission_mode, "plan");
    }

    #[test]
    fn turn_end_refreshes_declared_turn_end_pills_without_vertical_change() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 2,
            active_vertical_id: Some("pack-a".to_string()),
            vertical_packs: vec![serde_json::json!({
                "id": "pack-a",
                "status_pills": [{"id": "health", "label": "Health", "refresh_on": "turn_end"}]
            })],
            ..Default::default()
        };
        let active = Arc::new(Mutex::new(Some("s1".to_string())));
        apply_ui_event(
            &mut state,
            UiEvent::PromptDone {
                ok: true,
                paused: false,
                cancelled: false,
                verification_failed: false,
                session: "s1".to_string(),
                message: String::new(),
            },
            &active,
        );
        assert_eq!(state.active_vertical_id.as_deref(), Some("pack-a"));
        assert_eq!(
            vertical_refresh_for_event(&state, Some("pack-a"), true),
            Some(VerticalRefresh::Pills),
            "a turn_end pill must refresh even when the active vertical id is unchanged"
        );
        assert_eq!(
            vertical_refresh_for_event(&state, Some("pack-a"), false),
            None
        );
        state.vertical_packs = vec![serde_json::json!({
            "id": "pack-a",
            "status_pills": [{"id": "health", "label": "Health", "refresh_on": "manual"}]
        })];
        assert_eq!(
            vertical_refresh_for_event(&state, Some("pack-a"), true),
            None,
            "manual pills do not auto-refresh at turn_end"
        );
        assert_eq!(
            vertical_refresh_for_event(&state, Some("pack-b"), false),
            Some(VerticalRefresh::Pack),
            "vertical id changes still refresh the whole pack"
        );
    }

    #[test]
    fn stale_vertical_responses_are_bound_to_their_originating_selection() {
        let mut state = AppState {
            session: Some("session-a".to_string()),
            selection_generation: 1,
            active_vertical_id: Some("pack-a".to_string()),
            active_vertical: Some("Pack A".to_string()),
            active_mode: Some("focus".to_string()),
            ..Default::default()
        };
        let stale_scope = SelectionScope::new(Some("session-a".to_string()), 1);
        let active = Arc::new(Mutex::new(Some("session-b".to_string())));
        state.switch_session("session-b".to_string());
        let current_scope =
            SelectionScope::new(Some("session-b".to_string()), state.selection_generation);

        apply_ui_event(
            &mut state,
            UiEvent::SessionVertical {
                scope: stale_scope.clone(),
                value: serde_json::json!({
                    "vertical": {"id": "pack-a", "display_name": "Pack A"},
                    "mode": {"id": "focus"}
                }),
            },
            &active,
        );
        assert_eq!(state.active_vertical_id, None);
        assert_eq!(state.active_mode, None);

        apply_ui_event(
            &mut state,
            UiEvent::SessionVertical {
                scope: current_scope.clone(),
                value: serde_json::json!({
                    "vertical": {"id": "pack-b", "display_name": "Pack B"},
                    "mode": {"id": "review"}
                }),
            },
            &active,
        );
        assert_eq!(state.active_vertical_id.as_deref(), Some("pack-b"));

        apply_ui_event(
            &mut state,
            UiEvent::SessionVertical {
                scope: stale_scope.clone(),
                value: serde_json::json!({
                    "vertical": {"id": "pack-a", "display_name": "Pack A"},
                    "mode": {"id": "focus"}
                }),
            },
            &active,
        );
        assert_eq!(state.active_vertical_id.as_deref(), Some("pack-b"));

        let pills = serde_json::json!({
            "vertical": "pack-b",
            "status_pills": [{
                "id": "health",
                "label": "Health",
                "text": "ok",
                "tone": "ok",
                "ok": true
            }]
        });
        apply_ui_event(
            &mut state,
            UiEvent::StatusPills {
                scope: stale_scope.clone(),
                vertical: "pack-b".to_string(),
                status_pills_seq: 1,
                value: pills.clone(),
            },
            &active,
        );
        assert!(state.status_pills.is_empty());
        apply_ui_event(
            &mut state,
            UiEvent::StatusPills {
                scope: current_scope.clone(),
                vertical: "pack-a".to_string(),
                status_pills_seq: 2,
                value: pills.clone(),
            },
            &active,
        );
        assert!(state.status_pills.is_empty());
        apply_ui_event(
            &mut state,
            UiEvent::StatusPills {
                scope: current_scope.clone(),
                vertical: "pack-b".to_string(),
                status_pills_seq: 3,
                value: pills.clone(),
            },
            &active,
        );
        assert_eq!(state.status_pills.len(), 1);
        assert_eq!(state.status_pills[0].text, "ok");

        let newer = serde_json::json!({
            "status_pills": [{
                "id": "health",
                "label": "Health",
                "text": "newer",
                "tone": "ok",
                "ok": true
            }]
        });
        let older = serde_json::json!({
            "status_pills": [{
                "id": "health",
                "label": "Health",
                "text": "older",
                "tone": "ok",
                "ok": true
            }]
        });
        apply_ui_event(
            &mut state,
            UiEvent::StatusPills {
                scope: current_scope.clone(),
                vertical: "pack-b".to_string(),
                status_pills_seq: 5,
                value: newer,
            },
            &active,
        );
        apply_ui_event(
            &mut state,
            UiEvent::StatusPills {
                scope: current_scope.clone(),
                vertical: "pack-b".to_string(),
                status_pills_seq: 4,
                value: older,
            },
            &active,
        );
        assert_eq!(state.status_pills.len(), 1);
        assert_eq!(
            state.status_pills[0].text, "newer",
            "an older refresh response must not overwrite a newer one"
        );

        let settings = serde_json::json!({
            "vertical": "pack-b",
            "settings": [{
                "key": "endpoint",
                "label": "Endpoint",
                "kind": "string",
                "value": "https://new.test",
                "persisted": true
            }]
        });
        apply_ui_event(
            &mut state,
            UiEvent::PackSettings {
                scope: stale_scope,
                vertical: "pack-b".to_string(),
                value: settings.clone(),
            },
            &active,
        );
        assert!(state.pack_settings.is_empty());
        apply_ui_event(
            &mut state,
            UiEvent::PackSettings {
                scope: current_scope.clone(),
                vertical: "pack-a".to_string(),
                value: settings.clone(),
            },
            &active,
        );
        assert!(state.pack_settings.is_empty());
        apply_ui_event(
            &mut state,
            UiEvent::PackSettings {
                scope: SelectionScope::new(Some("session-b".to_string()), 1),
                vertical: "pack-b".to_string(),
                value: settings.clone(),
            },
            &active,
        );
        assert!(state.pack_settings.is_empty());
        apply_ui_event(
            &mut state,
            UiEvent::PackSettings {
                scope: current_scope,
                vertical: "pack-b".to_string(),
                value: settings,
            },
            &active,
        );
        assert_eq!(state.pack_settings.len(), 1);
        assert_eq!(state.pack_settings[0].value, "https://new.test");
    }

    #[test]
    fn stale_panels_display_is_discarded_after_session_or_vertical_change() {
        let mut state = AppState {
            session: Some("session-a".to_string()),
            selection_generation: 1,
            active_vertical_id: Some("pack-a".to_string()),
            panels_rows: vec!["previous rows".to_string()],
            ..Default::default()
        };
        let stale_scope = SelectionScope::new(Some("session-a".to_string()), 1);
        let active = Arc::new(Mutex::new(Some("session-b".to_string())));
        state.switch_session("session-b".to_string());
        apply_ui_event(
            &mut state,
            UiEvent::Panels {
                rows: vec!["session A pack settings".to_string()],
                scope: stale_scope,
                vertical: Some("pack-a".to_string()),
            },
            &active,
        );
        assert_eq!(state.panels_rows, vec!["previous rows".to_string()]);
        assert_eq!(
            state.mode,
            Mode::Chat,
            "a stale settings response must not open the Panels overlay"
        );

        state.active_vertical_id = Some("pack-b".to_string());
        let current_scope =
            SelectionScope::new(Some("session-b".to_string()), state.selection_generation);
        apply_ui_event(
            &mut state,
            UiEvent::Panels {
                rows: vec!["pack A settings".to_string()],
                scope: current_scope.clone(),
                vertical: Some("pack-a".to_string()),
            },
            &active,
        );
        assert_eq!(state.panels_rows, vec!["previous rows".to_string()]);
        assert_eq!(state.mode, Mode::Chat);

        apply_ui_event(
            &mut state,
            UiEvent::Panels {
                rows: vec!["pack B settings".to_string()],
                scope: current_scope,
                vertical: Some("pack-b".to_string()),
            },
            &active,
        );
        assert_eq!(state.panels_rows, vec!["pack B settings".to_string()]);
        assert_eq!(state.mode, Mode::Panels);
    }

    #[test]
    fn synchronized_frame_always_ends_on_drop() {
        let buffer = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        struct Shared(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Shared {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().expect("buffer").extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        {
            let _frame =
                SynchronizedFrame::begin(Shared(std::sync::Arc::clone(&buffer))).expect("begin");
        }
        let bytes = buffer.lock().expect("buffer").clone();
        let text = String::from_utf8(bytes).expect("utf8");
        assert!(text.starts_with("\x1b[?2026h"));
        assert!(text.ends_with("\x1b[?2026l"));
    }

    #[test]
    fn assistant_delta_only_applies_to_matching_session_and_generation() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 7,
            ..Default::default()
        };
        let active = Arc::new(Mutex::new(Some("s1".to_string())));
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "s1".to_string(),
                generation: 6,
                turn_id: Some("t0".to_string()),
                text: "stale".to_string(),
                reasoning: None,
            },
            &active,
        );
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "other".to_string(),
                generation: 7,
                turn_id: Some("t1".to_string()),
                text: "wrong session".to_string(),
                reasoning: None,
            },
            &active,
        );
        assert!(state.messages.is_empty());
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "s1".to_string(),
                generation: 7,
                turn_id: Some("t1".to_string()),
                text: "live".to_string(),
                reasoning: Some("plan".to_string()),
            },
            &active,
        );
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].text, "live");
        assert_eq!(state.messages[0].reasoning.as_deref(), Some("plan"));
    }

    #[test]
    fn successful_prompt_done_keeps_the_provisional_until_the_durable_message() {
        // PromptDone arrives before the poller has fetched the durable
        // assistant event. Clearing the provisional flag here would let the
        // durable message append a second copy of the answer next to the
        // bubble instead of replacing it.
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 7,
            pending: true,
            ..Default::default()
        };
        let active = Arc::new(Mutex::new(Some("s1".to_string())));
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "s1".to_string(),
                generation: 7,
                turn_id: Some("t1".to_string()),
                text: "answer".to_string(),
                reasoning: None,
            },
            &active,
        );
        apply_ui_event(
            &mut state,
            UiEvent::PromptDone {
                ok: true,
                paused: false,
                cancelled: false,
                verification_failed: false,
                session: "s1".to_string(),
                message: String::new(),
            },
            &active,
        );
        assert!(!state.pending);
        assert!(
            state.streaming_provisional,
            "the durable assistant message must be the one to consume the bubble"
        );
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "assistant_message", "data": { "turn_id": "t1", "text": "answer" } }
        })]);
        assert_eq!(state.messages.len(), 1, "no duplicate assistant message");
        assert!(!state.streaming_provisional);
    }

    #[test]
    fn failed_prompt_done_leaves_the_stream_to_durable_events() {
        // A failed turn journals an assistant message for the streamed partial
        // (plus the Error), so the prompt response must not close the stream:
        // only the durable events know the right moment. The prompt response
        // still clears pending and shows the failure.
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 7,
            pending: true,
            ..Default::default()
        };
        let active = Arc::new(Mutex::new(Some("s1".to_string())));
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "s1".to_string(),
                generation: 7,
                turn_id: Some("t1".to_string()),
                text: "partial".to_string(),
                reasoning: None,
            },
            &active,
        );
        apply_ui_event(
            &mut state,
            UiEvent::PromptDone {
                ok: false,
                paused: false,
                cancelled: false,
                verification_failed: false,
                session: "s1".to_string(),
                message: "backend exploded".to_string(),
            },
            &active,
        );
        assert!(!state.pending);
        assert!(
            state.streaming_provisional,
            "the durable assistant message of the failed turn still has to consume the bubble"
        );
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "s1".to_string(),
                generation: 7,
                turn_id: Some("t1".to_string()),
                text: " text".to_string(),
                reasoning: None,
            },
            &active,
        );
        assert!(
            state
                .messages
                .iter()
                .any(|message| message.text == "partial text"),
            "deltas of the still-unsettled turn keep applying until the journal closes it"
        );
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "assistant_message", "data": { "turn_id": "t1", "text": "partial text" } }
        })]);
        assert!(!state.streaming_provisional);
        state.apply_session_events(&[serde_json::json!({
            "seq": 2,
            "kind": { "type": "error", "data": { "error": { "message": "backend exploded", "code": "backend" } } }
        })]);
        let shown = state
            .messages
            .iter()
            .filter(|message| message.role == Role::Error)
            .count();
        assert_eq!(
            shown, 1,
            "the same failure must not be shown by both the prompt response and the durable error"
        );
        let answer_at = state
            .messages
            .iter()
            .position(|message| message.role == Role::Assistant)
            .expect("the settled answer");
        let error_at = state
            .messages
            .iter()
            .rposition(|message| message.role == Role::Error)
            .expect("the failure note");
        assert!(
            answer_at < error_at,
            "the failure note keeps its journal position after the answer it follows"
        );
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "s1".to_string(),
                generation: 7,
                turn_id: Some("t1".to_string()),
                text: " late".to_string(),
                reasoning: None,
            },
            &active,
        );
        assert!(
            state
                .messages
                .iter()
                .all(|message| !message.text.contains("late")),
            "a straggler delta must not reopen the failed turn's stream"
        );
    }

    #[test]
    fn a_cancelled_prompt_shows_no_error_note() {
        // Cancelling is an outcome, not a failure. The durable turn_cancelled
        // event renders the transcript note; the prompt response must not add
        // an error bubble for the stop, and the stream stays open until the
        // durable event finalizes the turn.
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 7,
            pending: true,
            ..Default::default()
        };
        let active = Arc::new(Mutex::new(Some("s1".to_string())));
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "s1".to_string(),
                generation: 7,
                turn_id: Some("t1".to_string()),
                text: "partial".to_string(),
                reasoning: None,
            },
            &active,
        );
        apply_ui_event(
            &mut state,
            UiEvent::PromptDone {
                ok: false,
                paused: false,
                cancelled: true,
                verification_failed: false,
                session: "s1".to_string(),
                message: "cancelled".to_string(),
            },
            &active,
        );
        assert!(!state.pending);
        assert!(
            state
                .messages
                .iter()
                .all(|message| message.role != Role::Error),
            "a user cancellation must not be shown as a failure"
        );
        assert!(
            state.streaming_provisional,
            "the durable turn_cancelled event closes the stream"
        );
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "assistant_message", "data": { "turn_id": "t1", "text": "partial" } }
        })]);
        state.apply_session_events(&[serde_json::json!({
            "seq": 2,
            "kind": { "type": "turn_cancelled", "data": { "turn_id": "t1", "reason": "client cancelled" } }
        })]);
        assert!(!state.streaming_provisional);
        let answers = state
            .messages
            .iter()
            .filter(|message| message.role == Role::Assistant)
            .count();
        assert_eq!(answers, 1, "the partial answer is shown exactly once");
    }

    #[test]
    fn a_verification_failed_prompt_shows_no_error_bubble() {
        // The verification stop means the retry budget ran out with checks
        // still failing. The answer is journaled as the durable assistant
        // message and verification_completed renders the failing checks, so
        // the prompt response must only report the status: repeating the
        // answer as an error bubble would duplicate it and mislabel a
        // verification outcome as a turn failure.
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 7,
            locale: fcode_tui::i18n::Locale::En,
            pending: true,
            ..Default::default()
        };
        let active = Arc::new(Mutex::new(Some("s1".to_string())));
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "s1".to_string(),
                generation: 7,
                turn_id: Some("t1".to_string()),
                text: "answer".to_string(),
                reasoning: None,
            },
            &active,
        );
        apply_ui_event(
            &mut state,
            UiEvent::PromptDone {
                ok: false,
                paused: false,
                cancelled: false,
                verification_failed: true,
                session: "s1".to_string(),
                message: "answer".to_string(),
            },
            &active,
        );
        assert!(!state.pending);
        assert_eq!(state.status, "verification failed");
        assert!(
            state.last_prompt_error.is_none(),
            "there is no prompt error to deduplicate against the durable events"
        );
        assert!(
            state
                .messages
                .iter()
                .all(|message| message.role != Role::Error),
            "the verification stop must not repeat the answer as an error note"
        );
        assert!(
            state.streaming_provisional,
            "the durable assistant message of the verification-failed turn still closes the stream"
        );
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "assistant_message", "data": { "turn_id": "t1", "text": "answer" } }
        })]);
        state.apply_session_events(&[serde_json::json!({
            "seq": 2,
            "kind": {
                "type": "verification_completed",
                "data": {
                    "turn_id": "t1",
                    "attempt": 2,
                    "max_attempts": 2,
                    "status": "failed",
                    "checks": [{
                        "name": "tests",
                        "program": "cargo",
                        "args": ["test"],
                        "passed": false,
                        "exit_code": 101,
                        "duration_ms": 12,
                        "output": "test failed"
                    }]
                }
            }
        })]);
        assert!(!state.streaming_provisional);
        let answers = state
            .messages
            .iter()
            .filter(|message| message.role == Role::Assistant)
            .count();
        assert_eq!(answers, 1, "the answer is shown exactly once");
        assert!(
            state
                .messages
                .iter()
                .all(|message| message.role != Role::Error),
            "the durable events must not add an error bubble either"
        );
        assert_eq!(state.verification_status, "failed");
    }

    #[test]
    fn a_rejected_prompt_does_not_finalize_another_turns_stream() {
        // Another client's running turn streams into a provisional bubble
        // without this client ever owning pending; the daemon rejects this
        // client's own prompt with a conflict. The rejection must leave the
        // other turn's stream alive.
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 7,
            pending: true,
            ..Default::default()
        };
        let active = Arc::new(Mutex::new(Some("s1".to_string())));
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "s1".to_string(),
                generation: 7,
                turn_id: Some("t-foreign".to_string()),
                text: "foreign answer".to_string(),
                reasoning: None,
            },
            &active,
        );
        apply_ui_event(
            &mut state,
            UiEvent::PromptDone {
                ok: false,
                paused: false,
                cancelled: false,
                verification_failed: false,
                session: "s1".to_string(),
                message: "session busy (409)".to_string(),
            },
            &active,
        );
        assert!(!state.pending);
        assert!(
            state.streaming_provisional,
            "a rejected request must not finalize the turn that is still running"
        );
        apply_ui_event(
            &mut state,
            UiEvent::AssistantDelta {
                session: "s1".to_string(),
                generation: 7,
                turn_id: Some("t-foreign".to_string()),
                text: " continues".to_string(),
                reasoning: None,
            },
            &active,
        );
        assert!(
            state
                .messages
                .iter()
                .any(|message| message.text == "foreign answer continues"),
            "the running turn's stream survives the rejection of an unrelated prompt"
        );
    }

    /// Parse `args`, poll the way `run` does, and return what two full passes ask.
    fn poll_requests(args: &[&str]) -> std::collections::BTreeSet<String> {
        let options = parse_options(args.iter().map(ToString::to_string).collect())
            .expect("valid arguments")
            .expect("options");
        let (client, requests) = slash::tests::attach_daemon();
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let (tx, _rx) = mpsc::sync_channel::<UiEvent>(64);
        runtime.spawn(client::poll_loop(
            client,
            Arc::new(Mutex::new(options.session)),
            Arc::new(AtomicU64::new(0)),
            tx,
        ));
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let sent = requests.lock().expect("request log").clone();
            // The swarm list is the last request of a pass.
            let passes = sent
                .iter()
                .filter(|request| request.starts_with("GET /api/v1/swarms "))
                .count();
            if passes >= 2 {
                return sent.into_iter().collect();
            }
            assert!(
                std::time::Instant::now() < deadline,
                "poller stalled: {sent:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn session_argument_stays_in_its_own_path_segment() {
        let without_session = poll_requests(&[]);
        for flag in ["--session", "--resume"] {
            let sent = poll_requests(&[flag, "../providers/a?b#c"]);
            let session_requests = sent.difference(&without_session).collect::<Vec<_>>();
            assert!(!session_requests.is_empty(), "{flag} polls its session");
            for request in session_requests {
                let path = "GET /api/v1/sessions/..%2Fproviders%2Fa%3Fb%23c";
                assert!(request.starts_with(path), "{flag} sent {request}");
            }
        }
    }

    #[test]
    fn dot_session_argument_asks_nothing_about_a_session() {
        assert_eq!(poll_requests(&["--session", ".."]), poll_requests(&[]));
    }

    #[test]
    fn compact_done_ignores_stale_session_or_generation() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 2,
            ..Default::default()
        };
        state.push_system("m1".to_string());
        state.push_system("m2".to_string());
        state.push_system("m3".to_string());
        let active = Arc::new(Mutex::new(Some("s1".to_string())));

        apply_ui_event(
            &mut state,
            UiEvent::CompactDone {
                session: "s1".to_string(),
                generation: 1,
                dropped: 1,
                retained: 2,
                result: Ok(vec!["notice".to_string()]),
            },
            &active,
        );
        assert_eq!(
            state.messages.len(),
            3,
            "stale generation must not mutate transcript"
        );

        apply_ui_event(
            &mut state,
            UiEvent::CompactDone {
                session: "s-other".to_string(),
                generation: 2,
                dropped: 1,
                retained: 2,
                result: Ok(vec!["notice".to_string()]),
            },
            &active,
        );
        assert_eq!(
            state.messages.len(),
            3,
            "other session must not mutate transcript"
        );

        apply_ui_event(
            &mut state,
            UiEvent::CompactDone {
                session: "s1".to_string(),
                generation: 2,
                dropped: 1,
                retained: 2,
                result: Ok(vec!["hook note".to_string()]),
            },
            &active,
        );
        assert_eq!(
            state.messages[0].text,
            "compacted 1 local message(s); journal retained"
        );
        assert!(state.messages.iter().any(|m| m.text == "hook note"));
        assert!(state.status.contains("hook notice"));
    }

    #[test]
    fn compact_done_preserves_messages_that_arrived_during_compaction() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 1,
            ..Default::default()
        };
        let active = Arc::new(Mutex::new(Some("s1".to_string())));
        // The request saw 20 messages and dropped the first 8.
        for index in 0..20 {
            state.push_system(format!("m{index}"));
        }
        let captured = state.messages.len();
        let dropped = captured - 12;
        let retained = 12;
        // Five poller updates arrived while the request was in flight; appends
        // only extend the tail and never bump the selection generation.
        for index in 20..25 {
            state.push_system(format!("m{index}"));
        }

        apply_ui_event(
            &mut state,
            UiEvent::CompactDone {
                session: "s1".to_string(),
                generation: 1,
                dropped,
                retained,
                result: Ok(Vec::new()),
            },
            &active,
        );

        assert_eq!(
            state.messages.len(),
            25 - dropped + 1,
            "only the captured prefix is removed, plus the compaction note"
        );
        assert_eq!(
            state.messages[0].text,
            "compacted 8 local message(s); journal retained"
        );
        assert_eq!(state.messages[1].text, "m8", "the retained tail stays");
        assert_eq!(
            state.messages[17].text, "m24",
            "messages that arrived mid-flight are preserved"
        );
        assert!(state.status.contains("local transcript compacted"));

        // A cleared transcript invalidates the captured boundary, so the
        // stale result must be ignored instead of fabricating a note.
        state.messages.clear();
        apply_ui_event(
            &mut state,
            UiEvent::CompactDone {
                session: "s1".to_string(),
                generation: 1,
                dropped,
                retained,
                result: Ok(Vec::new()),
            },
            &active,
        );
        assert!(
            state.messages.is_empty(),
            "a stale result on a cleared transcript is ignored"
        );
        assert!(state.status.contains("transcript changed"));
    }

    #[test]
    fn ensure_live_session_appends_session_start_notices_after_switch() {
        use std::io::{BufRead, BufReader, Read, Write};

        const NEW_SESSION: &str = "019b0000-0000-7000-8000-0000000000d4";
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock daemon");
        let address = listener.local_addr().expect("mock address");
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(&stream);
                let mut head = Vec::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or_default() == 0 {
                        break;
                    }
                    let trimmed = line.trim_end();
                    if trimmed.is_empty() {
                        break;
                    }
                    head.push(trimmed.to_string());
                }
                let length = head
                    .iter()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        if name.eq_ignore_ascii_case("content-length") {
                            value.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                let mut body = vec![0u8; length];
                if length > 0 {
                    let _ = reader.read_exact(&mut body);
                }
                let payload = serde_json::json!({
                    "session": {"id": NEW_SESSION, "title": "lazy", "status": "active"},
                    "hooks": {"session_start": {
                        "event": "session_start",
                        "blocked": false,
                        "results": [{
                            "plugin": "demo",
                            "hook": "start",
                            "event": "session_start",
                            "action": "warn",
                            "status": "failed",
                            "ok": false,
                            "blocked": false,
                            "exit_code": 3,
                            "message": "session_start warning",
                            "stdout": "",
                            "stderr": "boom",
                            "duration_ms": 5
                        }]
                    }}
                })
                .to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
            }
        });
        let client = DaemonClient::new(format!("http://{address}")).expect("client");
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let active = Arc::new(Mutex::new(None));
        let mut state = AppState {
            model: "mock/model-x".to_string(),
            ..Default::default()
        };

        let session = ensure_live_session(&mut state, &runtime, &client, &active)
            .expect("lazy session creation")
            .expect("session id");

        assert_eq!(session, NEW_SESSION);
        assert_eq!(state.session.as_deref(), Some(NEW_SESSION));
        assert_eq!(
            active.lock().expect("active session").as_deref(),
            Some(NEW_SESSION)
        );
        assert!(
            state
                .messages
                .iter()
                .any(|message| message.text == "[hook:demo/start] session_start warning"),
            "switch_session must not discard fresh session_start notices: {:?}",
            state
                .messages
                .iter()
                .map(|message| message.text.as_str())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn hook_notices_surface_for_active_session() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..Default::default()
        };
        let active = Arc::new(Mutex::new(Some("s1".to_string())));

        apply_ui_event(
            &mut state,
            UiEvent::HookNotices {
                session: "s1".to_string(),
                notices: vec![
                    "[hook:demo/start] session_start warning".to_string(),
                    "[hook:demo/prompt] prompt_sent annotation".to_string(),
                ],
            },
            &active,
        );

        assert!(
            state
                .messages
                .iter()
                .any(|m| m.text == "[hook:demo/start] session_start warning")
        );
        assert!(
            state
                .messages
                .iter()
                .any(|m| m.text == "[hook:demo/prompt] prompt_sent annotation")
        );
        assert!(state.status.contains("2 hook notice"));
    }

    #[test]
    fn hook_notices_ignore_other_session() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..Default::default()
        };
        let active = Arc::new(Mutex::new(Some("s1".to_string())));

        apply_ui_event(
            &mut state,
            UiEvent::HookNotices {
                session: "s-other".to_string(),
                notices: vec!["[hook:demo/start] session_start warning".to_string()],
            },
            &active,
        );

        assert!(state.messages.is_empty());
    }
}
