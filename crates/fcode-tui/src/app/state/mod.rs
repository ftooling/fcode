// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! TUI state, i18n locale, and modal mode.

use super::animation::AnimationState;
use super::commands::{COMMANDS, Command};
use super::extensions::{PackSetting, StatusPill};
use crate::i18n::{self, Locale, Strings};
use ratatui::style::Color;
use serde_json::Value;
use std::collections::BTreeMap;

mod reducers;
pub mod types;
pub use types::*;

/// TUI application state.
#[derive(Debug, Clone)]
pub struct AppState {
    /// Workspace.
    pub workspace: String,
    /// Git branch.
    pub branch: String,
    /// Active route.
    pub model: String,
    /// Active session id.
    pub session: Option<String>,
    /// Monotonic selection generation for stale-snapshot rejection.
    pub selection_generation: u64,
    /// Session status.
    pub session_status: String,
    /// Verification state of the latest turn (`not_checked`, `passed`, `failed`).
    pub verification_status: String,
    /// Bounded verification check outcomes from the latest attempt.
    pub verification_checks: Vec<VerificationCheckView>,
    /// Whether the selected session's workspace is confirmed by the daemon.
    pub workspace_confirmed: bool,
    /// Session title.
    pub title: String,
    /// Provider readiness.
    pub providers: Vec<ProviderRow>,
    /// Allowlisted models.
    pub models: Vec<ModelRow>,
    /// Sessions.
    pub sessions: Vec<SessionRow>,
    /// Transcript.
    pub messages: Vec<Message>,
    /// Latest diff.
    pub diff: Vec<DiffLine>,
    /// Whether the diff review is open.
    pub diff_open: bool,
    /// Pending approval.
    pub approval: Option<ApprovalCard>,
    /// Whether the approval card shows the exact arguments.
    pub approval_inspect: bool,
    /// Swarm panel.
    pub swarm: Option<SwarmState>,
    /// Swarm panel visibility.
    pub swarm_open: bool,
    /// Input buffer.
    pub input: String,
    /// Cursor position in characters from the start of the input.
    pub cursor: usize,
    /// Session permission mode shown by the footer.
    pub permission_mode: String,
    /// Reasoning effort shown by the footer.
    pub reasoning_effort: String,
    /// Light terminal theme request.
    pub theme_light: bool,
    /// Active TUI theme.
    pub theme: TuiTheme,
    /// Mode.
    pub mode: Mode,
    /// Palette/slash selection.
    pub selection: usize,
    /// Directory currently shown in the workspace picker.
    pub dir_path: String,
    /// Directory names shown in the workspace picker.
    pub dir_entries: Vec<String>,
    /// Workspace-picker selection row.
    pub dir_selection: usize,
    /// Footer status.
    pub status: String,
    /// Prompt history, newest last.
    pub history: Vec<String>,
    /// Prompt-history cursor; `None` means live input.
    pub history_index: Option<usize>,
    /// Scroll offset.
    pub scroll: usize,
    /// Follow the transcript tail.
    pub follow: bool,
    /// Prompt in flight.
    pub pending: bool,
    /// Whether this client submitted the in-flight prompt.
    pub local_pending: bool,
    /// Fullscreen viewport.
    pub fullscreen: bool,
    /// Last event sequence applied.
    pub last_seq: u64,
    /// Brand animation clock and working scanner.
    pub animation: AnimationState,
    /// Last assistant reasoning open state.
    pub memory: Vec<String>,
    /// MCP rows.
    pub mcp: Vec<String>,
    /// Live connected MCP servers and tools for the active session.
    pub session_mcp: Option<Value>,
    /// Active UI locale (`en` default, `tr` supported).
    pub locale: Locale,
    /// Cached lines for `/automations` overlay.
    pub automations_rows: Vec<String>,
    /// Cached lines for `/providers` overlay.
    pub providers_rows: Vec<String>,
    /// Cached lines for `/plugins` overlay.
    pub plugins_rows: Vec<String>,
    /// Cached active vertical workbench packs.
    pub vertical_packs: Vec<Value>,
    /// Active vertical display label.
    pub active_vertical: Option<String>,
    /// Active vertical id.
    pub active_vertical_id: Option<String>,
    /// Active vertical accent hex token.
    pub active_vertical_accent: Option<String>,
    /// Active vertical mode id.
    pub active_mode: Option<String>,
    /// Cached lines for `/panels` overlay.
    pub panels_rows: Vec<String>,
    /// Validated statusline/header pills for the active vertical pack.
    pub status_pills: Vec<StatusPill>,
    /// Highest status pill refresh sequence applied.
    pub status_pills_seq: u64,
    /// Last fail-closed status pill payload error, if any.
    pub status_pills_error: Option<String>,
    /// Validated pack-scoped settings for the active vertical pack.
    pub pack_settings: Vec<PackSetting>,
    /// Last fail-closed pack settings payload error, if any.
    pub pack_settings_error: Option<String>,
    /// Cached per-session notes.
    pub notes: Vec<Value>,
    /// Cached lines for `/notes` overlay.
    pub notes_rows: Vec<String>,
    /// Cached lines for `/skills` overlay.
    pub skills_rows: Vec<String>,
    /// Cached lines for `/usage` overlay.
    pub usage_rows: Vec<String>,
    /// Search query in the interactive help overlay.
    pub help_query: String,
    /// Discovered git repos.
    pub discovered_repos: Vec<RepoRow>,
    /// Selected repo path.
    pub selected_repo: Option<String>,
    /// Known environments.
    pub environments: Vec<EnvRow>,
    /// Active environment name.
    pub active_environment: String,
    /// Update banner/status info.
    pub update_info: Option<UpdateBannerInfo>,
    /// Recent artifacts.
    pub artifacts: Vec<ArtifactRow>,
    /// Whether tool groups are expanded in UI.
    pub expanded_tool_groups: bool,
    /// Queued follow-up prompts shown in the compact composer strip.
    pub queue: Vec<String>,
    /// Cumulative input tokens in the active session transcript.
    pub tokens_in: u64,
    /// Cumulative output tokens in the active session transcript.
    pub tokens_out: u64,
    /// Whether the workspace picker is browsing a remote environment.
    pub remote_cd: bool,
    /// Cached git-tracked workspace files for `@` mentions.
    pub mention_files: Vec<String>,
    /// Whether the mention file index is loading.
    pub mention_loading: bool,
    /// Whether the trailing assistant message is a provisional stream target.
    pub streaming_provisional: bool,
    /// Turn the provisional stream belongs to, when the daemon reported one.
    pub streaming_turn: Option<String>,
    /// Recent turns whose durable terminal event was applied, oldest first.
    pub finalized_turns: std::collections::VecDeque<String>,
    /// Failure note the prompt response already showed for the current turn.
    /// The durable `Error` event arrives after the prompt response and must
    /// not render the same failure a second time; it is cleared when a note
    /// is consumed or a new prompt starts.
    pub last_prompt_error: Option<String>,
    /// Exact footer text currently showing a live provider-retry wait. The
    /// durable notice stays in the transcript even when it is historical;
    /// only an active turn owns this live status.
    pub live_retry_status: Option<String>,
    /// Retry notice replayed while the session status was still unknown, kept
    /// until the summary confirms an active turn or discards a finished one.
    pub deferred_retry_status: Option<String>,
}

impl Default for AppState {
    fn default() -> Self {
        let initial_locale = fcode_provider::config_store::load_settings()
            .ok()
            .and_then(|s| Locale::parse(&s.locale))
            .unwrap_or(Locale::En);
        let theme_name = fcode_provider::config_store::load_settings()
            .ok()
            .map(|s| s.theme)
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "dark".to_string());
        Self {
            workspace: std::env::current_dir()
                .map(|path| fcode_protocol::normalize_display_path(&path.display().to_string()))
                .unwrap_or_else(|_| ".".to_string()),
            branch: "main".to_string(),
            // Zero default bias: the runner resolves the first ready route
            // from the daemon; a bare default carries no vendor.
            model: String::new(),
            session: None,
            selection_generation: 0,
            session_status: "connecting".to_string(),
            verification_status: "not_checked".to_string(),
            verification_checks: Vec::new(),
            workspace_confirmed: false,
            title: "new session".to_string(),
            providers: Vec::new(),
            models: Vec::new(),
            sessions: Vec::new(),
            messages: Vec::new(),
            diff: Vec::new(),
            diff_open: true,
            approval: None,
            approval_inspect: false,
            swarm: None,
            swarm_open: true,
            input: String::new(),
            cursor: 0,
            permission_mode: "ask".to_string(),
            reasoning_effort: "high".to_string(),
            theme_light: false,
            theme: TuiTheme { theme_name },
            mode: Mode::Chat,
            selection: 0,
            dir_path: String::new(),
            dir_entries: Vec::new(),
            dir_selection: 0,
            status: "ready · Ctrl+P palette · / commands · Tab swarm".to_string(),
            history: Vec::new(),
            history_index: None,
            scroll: 0,
            follow: true,
            pending: false,
            local_pending: false,
            fullscreen: false,
            last_seq: 0,
            animation: AnimationState::default(),
            memory: Vec::new(),
            mcp: Vec::new(),
            session_mcp: None,
            locale: initial_locale,
            automations_rows: Vec::new(),
            providers_rows: Vec::new(),
            plugins_rows: Vec::new(),
            vertical_packs: Vec::new(),
            active_vertical: None,
            active_vertical_id: None,
            active_vertical_accent: None,
            active_mode: None,
            panels_rows: Vec::new(),
            status_pills: Vec::new(),
            status_pills_seq: 0,
            status_pills_error: None,
            pack_settings: Vec::new(),
            pack_settings_error: None,
            notes: Vec::new(),
            notes_rows: Vec::new(),
            skills_rows: Vec::new(),
            usage_rows: Vec::new(),
            help_query: String::new(),
            discovered_repos: Vec::new(),
            selected_repo: None,
            environments: Vec::new(),
            active_environment: String::new(),
            update_info: None,
            artifacts: Vec::new(),
            expanded_tool_groups: false,
            queue: Vec::new(),
            tokens_in: 0,
            tokens_out: 0,
            remote_cd: false,
            mention_files: Vec::new(),
            mention_loading: false,
            streaming_provisional: false,
            streaming_turn: None,
            finalized_turns: std::collections::VecDeque::new(),
            last_prompt_error: None,
            live_retry_status: None,
            deferred_retry_status: None,
        }
    }
}

impl AppState {
    /// Localized static UI string bundle for the active [`Self::locale`].
    #[must_use]
    pub fn t(&self) -> &'static Strings {
        i18n::strings(self.locale)
    }

    /// Canonical welcome subtitle from `shared/brand-copy.json`, shared with
    /// Desktop. Never falls back to local swarm hype: the English brand copy
    /// is the last resort so the subtitle is always the canonical product text.
    #[must_use]
    pub fn welcome_subtitle(&self) -> &'static str {
        fcode_brand::copy::copy_for(self.locale.as_str(), "welcome.subtitle")
            .or_else(|| fcode_brand::copy::copy_for("en", "welcome.subtitle"))
            .unwrap_or_else(|| self.t().tagline)
    }

    /// Queue a follow-up prompt and return its position (1-based).
    pub fn queue_followup(&mut self, prompt: impl Into<String>) -> usize {
        let prompt = prompt.into();
        self.queue.push(prompt);
        self.queue.len()
    }

    /// Promote the oldest queued follow-up for `/steer`.
    pub fn take_queued(&mut self) -> Option<String> {
        if self.queue.is_empty() {
            None
        } else {
            Some(self.queue.remove(0))
        }
    }

    /// Switch the active UI locale (`en` or `tr`).
    pub fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
        self.status = format!("{} ({})", self.t().language_switched, locale.as_str());
    }
    /// Push a status line.
    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    /// Replace the input and move the cursor to the end.
    pub fn set_input(&mut self, value: impl Into<String>) {
        self.input = value.into();
        self.cursor = self.input.chars().count();
    }

    /// Insert one character at the cursor.
    pub fn insert_char(&mut self, ch: char) {
        let mut chars = self.input.chars().collect::<Vec<_>>();
        let cursor = self.cursor.min(chars.len());
        chars.insert(cursor, ch);
        self.input = chars.into_iter().collect();
        self.cursor = cursor + 1;
    }

    /// Delete the character before the cursor.
    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let mut chars = self.input.chars().collect::<Vec<_>>();
        chars.remove(self.cursor - 1);
        self.input = chars.into_iter().collect();
        self.cursor -= 1;
    }

    /// Delete the character under the cursor.
    pub fn delete_at_cursor(&mut self) {
        let mut chars = self.input.chars().collect::<Vec<_>>();
        if self.cursor < chars.len() {
            chars.remove(self.cursor);
            self.input = chars.into_iter().collect();
        }
    }

    /// Delete the word before the cursor (`Ctrl+W`).
    pub fn delete_word(&mut self) {
        let mut chars = self.input.chars().collect::<Vec<_>>();
        let cursor = self.cursor.min(chars.len());
        let mut start = cursor;
        while start > 0 && chars[start - 1].is_whitespace() {
            start -= 1;
        }
        while start > 0 && !chars[start - 1].is_whitespace() {
            start -= 1;
        }
        chars.drain(start..cursor);
        self.cursor = start;
        self.input = chars.into_iter().collect();
    }

    /// Recall a previous prompt (`Up`).
    pub fn history_previous(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let index = self
            .history_index
            .map_or(self.history.len() - 1, |index| index.saturating_sub(1));
        self.history_index = Some(index);
        let prompt = self.history[index].clone();
        self.set_input(prompt);
    }

    /// Move forward in prompt history (`Down`).
    pub fn history_next(&mut self) {
        let Some(index) = self.history_index else {
            return;
        };
        if index + 1 >= self.history.len() {
            self.history_index = None;
            self.set_input("");
        } else {
            self.history_index = Some(index + 1);
            let prompt = self.history[index + 1].clone();
            self.set_input(prompt);
        }
    }

    /// Remember a submitted prompt for history navigation.
    pub fn remember_prompt(&mut self, prompt: &str) {
        if prompt.trim().is_empty() {
            return;
        }
        if self.history.last().map(String::as_str) != Some(prompt) {
            self.history.push(prompt.to_string());
            if self.history.len() > 100 {
                self.history.remove(0);
            }
        }
        self.history_index = None;
    }

    /// Move the cursor left.
    pub fn cursor_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    /// Move the cursor right.
    pub fn cursor_right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.input.chars().count());
    }

    /// Move the cursor to the start.
    pub fn cursor_home(&mut self) {
        self.cursor = 0;
    }

    /// Move the cursor to the end.
    pub fn cursor_end(&mut self) {
        self.cursor = self.input.chars().count();
    }

    /// Open a mode and reset selection.
    pub fn open_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.selection = 0;
        self.scroll = 0;
    }

    /// Close an overlay.
    pub fn close_mode(&mut self) {
        self.mode = Mode::Chat;
        self.selection = 0;
        self.scroll = 0;
    }

    /// Open the workspace picker at the current workspace.
    pub fn open_workspace_picker(&mut self) {
        self.dir_path = self.workspace.clone();
        self.dir_selection = 0;
        self.refresh_dir_entries();
        self.open_mode(Mode::WorkspacePicker);
    }

    /// Reload the directory list for the workspace picker.
    pub fn refresh_dir_entries(&mut self) {
        self.dir_entries = directory_entries(std::path::Path::new(&self.dir_path));
        self.dir_selection = 0;
    }

    /// Move the workspace picker to `path` when it is a directory.
    pub fn enter_directory(&mut self, path: &std::path::Path) -> bool {
        if !path.is_dir() {
            return false;
        }
        self.dir_path = path.display().to_string();
        self.refresh_dir_entries();
        true
    }

    /// Live companion state used by the header, welcome screen, and footer.
    #[must_use]
    pub fn companion_state(&self) -> (&'static str, &'static str, Color) {
        if self.approval.is_some() {
            return ("waiting for approval", "◍", WARNING);
        }
        if self.pending {
            let running_tool = self
                .messages
                .last()
                .is_some_and(|message| message.tools.iter().any(|tool| tool.ok.is_none()));
            return if running_tool {
                ("running tool", "◈", PURPLE)
            } else {
                ("thinking", "◈", ACCENT)
            };
        }
        if let Some(swarm) = &self.swarm
            && matches!(swarm.status.as_str(), "running" | "planning" | "active")
        {
            return ("swarm active", "▲", PURPLE);
        }
        if self
            .messages
            .last()
            .is_some_and(|message| message.role == Role::Error)
        {
            return ("error", "✖", DANGER);
        }
        match self.verification_status.as_str() {
            "failed" => return ("verification failed", "✖", DANGER),
            "passed" => return ("verified", "✔", SUCCESS),
            _ => {}
        }
        if self.status.contains("turn completed") {
            return ("not checked", "◇", WARNING);
        }
        if self.status.contains("verified") {
            return ("verified", "✔", SUCCESS);
        }
        ("idle", "◇", MUTED)
    }

    /// Localized verification badge label and color for the header.
    #[must_use]
    pub fn verification_badge(&self) -> (String, Color) {
        match self.verification_status.as_str() {
            "failed" => (self.t().status_verification_failed.to_string(), DANGER),
            "passed" => (self.t().status_verified.to_string(), SUCCESS),
            _ => (self.t().status_not_checked.to_string(), MUTED),
        }
    }

    /// Apply one status pill payload, clearing stale pills on malformed or
    /// oversized input so untrusted data never reaches rendering.
    pub fn apply_status_pills_payload(&mut self, payload: &Value) {
        match super::extensions::parse_status_pills_payload(payload) {
            Ok(pills) => {
                self.status_pills = pills;
                self.status_pills_error = None;
            }
            Err(error) => {
                self.status_pills.clear();
                self.status_pills_error = Some(error);
            }
        }
    }

    /// Apply one pack settings payload, failing closed on bad input.
    pub fn apply_pack_settings_payload(&mut self, payload: &Value) {
        match super::extensions::parse_pack_settings_payload(payload) {
            Ok(settings) => {
                self.pack_settings = settings;
                self.pack_settings_error = None;
            }
            Err(error) => {
                self.pack_settings.clear();
                self.pack_settings_error = Some(error);
            }
        }
    }

    /// Clear pack-scoped extension state when no vertical is active.
    pub fn clear_vertical_extensions(&mut self) {
        self.status_pills.clear();
        self.status_pills_error = None;
        self.pack_settings.clear();
        self.pack_settings_error = None;
    }

    /// Drop vertical ownership and extension state when the selected session
    /// changes so stale pack commands/settings can never target another session.
    pub fn clear_active_vertical(&mut self) {
        self.active_vertical = None;
        self.active_vertical_id = None;
        self.active_vertical_accent = None;
        self.active_mode = None;
        self.clear_vertical_extensions();
    }

    /// Commands matching the current slash prefix.
    #[must_use]
    pub fn slash_matches(&self) -> Vec<Command> {
        let query = self.input.trim_start();
        COMMANDS
            .iter()
            .copied()
            .filter(|command| {
                query.is_empty()
                    || command
                        .name
                        .starts_with(query.split_whitespace().next().unwrap_or(""))
            })
            .collect()
    }

    /// Selected command in an overlay.
    #[must_use]
    pub fn selected_command(&self) -> Option<Command> {
        self.slash_matches().get(self.selection).copied()
    }
}

pub(crate) use reducers::*;
