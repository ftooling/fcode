// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! TUI state, reducers, and shared model types.

use ratatui::style::Color;
use serde_json::Value;

pub const ACCENT: Color = Color::Rgb(88, 196, 220);
pub const TEXT: Color = Color::Rgb(215, 224, 234);
pub const MUTED: Color = Color::Rgb(124, 143, 165);
pub const SUCCESS: Color = Color::Rgb(125, 211, 168);
pub const WARNING: Color = Color::Rgb(245, 196, 81);
pub const DANGER: Color = Color::Rgb(255, 107, 107);
pub const PURPLE: Color = Color::Rgb(180, 142, 173);
pub const PANEL: Color = Color::Rgb(24, 34, 46);
pub const BORDER: Color = Color::Rgb(111, 129, 153);

/// One diff line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    /// `+`, `-`, or space.
    pub marker: char,
    /// Line contents.
    pub text: String,
    /// Old line number when the engine emitted one.
    pub old_line: Option<u32>,
    /// New line number when the engine emitted one.
    pub new_line: Option<u32>,
}

/// One verification check result shown in the TUI.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VerificationCheckView {
    /// Check name.
    pub name: String,
    /// Program executed.
    pub program: String,
    /// Program arguments.
    pub args: Vec<String>,
    /// Whether the check passed.
    pub passed: bool,
    /// Duration in milliseconds.
    pub duration_ms: u64,
    /// Bounded output.
    pub output: String,
}

/// One approval card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalCard {
    /// Durable approval id from the engine journal.
    pub approval_id: String,
    /// Capability kind.
    pub kind: String,
    /// Short summary.
    pub summary: String,
    /// `pending`, `approved`, `approved_for_session`, or `denied`.
    pub state: String,
    /// Exact tool arguments, shown by Inspect.
    pub arguments: Value,
}

/// Message role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// User prompt.
    User,
    /// Assistant answer.
    Assistant,
    /// System note.
    System,
    /// Error.
    Error,
}

/// One tool card attached to an assistant message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCard {
    /// fcode call id.
    pub call_id: String,
    /// Tool name.
    pub tool: String,
    /// Target path/query/program.
    pub target: String,
    /// Success state; `None` while running.
    pub ok: Option<bool>,
    /// Bounded output.
    pub output: String,
}

/// One transcript message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Role.
    pub role: Role,
    /// Text.
    pub text: String,
    /// Reasoning, when the provider returned it.
    pub reasoning: Option<String>,
    /// Whether reasoning is expanded.
    pub reasoning_open: bool,
    /// Tools executed for this answer.
    pub tools: Vec<ToolCard>,
    /// Model label.
    pub model: Option<String>,
    /// Usage summary.
    pub usage: Option<String>,
}

impl Message {
    pub(super) fn assistant() -> Self {
        Self {
            role: Role::Assistant,
            text: String::new(),
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        }
    }
}

/// Provider readiness row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProviderRow {
    /// Provider id.
    pub id: String,
    /// Ready.
    pub ready: bool,
    /// Built-in.
    pub builtin: bool,
}

/// Model row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelRow {
    /// Full route.
    pub route: String,
    /// Capability.
    pub capability: String,
    /// Ready.
    pub ready: bool,
}

/// Session row for the tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionRow {
    /// Session id.
    pub id: String,
    /// Parent id.
    pub parent: Option<String>,
    /// Title.
    pub title: String,
    /// Status.
    pub status: String,
    /// Model.
    pub model: String,
    /// Last sequence.
    pub last_seq: u64,
}

/// One swarm agent row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRow {
    /// Agent id.
    pub id: String,
    /// Role.
    pub role: String,
    /// Model.
    pub model: String,
    /// State.
    pub state: String,
    /// Detail or active tool.
    pub detail: String,
    /// Isolated worktree.
    pub worktree: Option<String>,
    /// Whether completed successfully.
    pub ok: Option<bool>,
}

/// One Antigravity-style inter-agent message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmMessage {
    /// Sender role.
    pub from: String,
    /// Recipient role, or `all`.
    pub to: String,
    /// Message text.
    pub text: String,
    /// Monotonic sequence.
    pub seq: u64,
}

/// Live swarm panel state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SwarmState {
    /// Run id.
    pub run_id: String,
    /// Goal.
    pub goal: String,
    /// Status.
    pub status: String,
    /// Plan task count.
    pub plan_tasks: usize,
    /// Critic notes.
    pub critic: Option<String>,
    /// Agents in spawn order.
    pub agents: Vec<AgentRow>,
    /// Logical files touched.
    pub files: Vec<String>,
    /// Conflicts observed.
    pub conflicts: Vec<String>,
    /// Event count.
    pub events: usize,
    /// Inter-agent messages in sequence order.
    pub messages: Vec<SwarmMessage>,
}

/// Interaction mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Chat input.
    Chat,
    /// Ctrl+P command palette.
    Palette,
    /// Slash command completion.
    Slash,
    /// Model picker.
    ModelPicker,
    /// Session tree.
    SessionTree,
    /// Local directory picker for `/cd`.
    WorkspacePicker,
    /// Memory explorer.
    Memory,
    /// MCP explorer.
    Mcp,
    /// Natural-language Automation planner & active jobs overlay.
    Automations,
    /// Multi-key provider pool health & setup overlay.
    Providers,
    /// Cordis plugins explorer overlay.
    Plugins,
    /// Declarative vertical panels overlay.
    Panels,
    /// Per-session notes overlay.
    Notes,
    /// Skills explorer overlay (built-in, global, workspace).
    Skills,
    /// Local-first telemetry & usage summary overlay.
    Usage,
    /// Session mode picker overlay.
    ModePicker,
    /// Multi-repository picker overlay.
    RepoPicker,
    /// Execution environment picker overlay.
    EnvPicker,
    /// Theme picker overlay.
    ThemePicker,
    /// Artifacts viewer/export overlay.
    Artifacts,
    /// Secret-safe config importer overlay.
    Importer,
    /// Update checker/apply overlay.
    Updates,
    /// Setup/onboarding checklist overlay.
    Setup,
    /// Diagnostics telemetry & bug-report overlay.
    Telemetry,
    /// Session identity, environment, model, and token breakdown.
    SessionInfo,
    /// `@` file mention picker.
    Mention,
    /// Help.
    Help,
}

impl Mode {
    /// Label for the footer.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Palette => "palette",
            Self::Slash => "slash",
            Self::ModelPicker => "models",
            Self::SessionTree => "tree",
            Self::WorkspacePicker => "workspace",
            Self::Memory => "memory",
            Self::Mcp => "mcp",
            Self::Automations => "automations",
            Self::Providers => "providers",
            Self::Plugins => "plugins",
            Self::Panels => "panels",
            Self::Notes => "notes",
            Self::Skills => "skills",
            Self::Usage => "usage",
            Self::ModePicker => "mode",
            Self::RepoPicker => "repos",
            Self::EnvPicker => "env",
            Self::ThemePicker => "theme",
            Self::Artifacts => "artifacts",
            Self::Importer => "import",
            Self::Updates => "updates",
            Self::Setup => "setup",
            Self::Telemetry => "telemetry",
            Self::SessionInfo => "session",
            Self::Mention => "files",
            Self::Help => "help",
        }
    }
}

/// Git repo row for /repos.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepoRow {
    /// Absolute or display path.
    pub path: String,
    /// Current branch name.
    pub branch: String,
    /// Whether this is the active workspace.
    pub active: bool,
}

/// Environment row for /env.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvRow {
    /// Environment name/id.
    pub name: String,
    /// Short description or status.
    pub detail: String,
    /// Whether active.
    pub active: bool,
}

/// Update banner info.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateBannerInfo {
    /// Current version.
    pub current: String,
    /// Latest available version.
    pub latest: String,
    /// Whether an update is available.
    pub available: bool,
    /// Release URL or note.
    pub url: String,
    /// Full Markdown release notes body for the in-app renderer.
    pub notes: String,
}

/// Artifact row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArtifactRow {
    /// Artifact id.
    pub id: String,
    /// Kind (file, image, diff, etc).
    pub kind: String,
    /// Display title/path.
    pub title: String,
    /// Optional detail.
    pub detail: String,
}

/// Import source row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportSourceRow {
    /// Source id/name.
    pub name: String,
    /// Whether selected.
    pub selected: bool,
    /// Status/detail.
    pub detail: String,
}

/// TUI theme selection state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiTheme {
    /// Theme name (e.g. "dark", "tokyo-night").
    pub theme_name: String,
}

impl Default for TuiTheme {
    fn default() -> Self {
        Self {
            theme_name: "dark".to_string(),
        }
    }
}
