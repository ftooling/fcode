// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Main Ratatui rendering: header, transcript, welcome, swarm, diff, input.

use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Widget, Wrap};

use super::mascot::{self, Expression};
use super::state::*;
use super::themes::{ThemeId, ThemePalette};

fn luma(color: Color) -> u16 {
    match color {
        Color::Rgb(r, g, b) => (u16::from(r) * 30 + u16::from(g) * 59 + u16::from(b) * 11) / 100,
        _ => 128,
    }
}

fn ansi_color(color: Color) -> Color {
    let Color::Rgb(r, g, b) = color else {
        return color;
    };
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max > 220 && min < 80 {
        Color::Red
    } else if r > 180 && g > 150 && b < 130 {
        Color::Yellow
    } else if b > 150 && g > 140 {
        Color::Cyan
    } else if r > 140 && b > 140 {
        Color::Magenta
    } else if luma(color) > 170 {
        Color::White
    } else if luma(color) > 100 {
        Color::Gray
    } else {
        Color::DarkGray
    }
}

fn light_ink(color: Color) -> Color {
    match luma(color) {
        0..=90 => Color::Rgb(107, 114, 128),
        91..=170 => Color::Rgb(79, 88, 102),
        _ => Color::Rgb(17, 19, 24),
    }
}

fn light_ground(color: Color) -> Color {
    match color {
        Color::Rgb(_, _, _) if luma(color) < 90 => Color::Rgb(243, 243, 241),
        other => other,
    }
}

fn remap_palette(color: Color, palette: &ThemePalette) -> Color {
    if color == TEXT {
        palette.text
    } else if color == MUTED {
        palette.muted
    } else if color == ACCENT {
        palette.accent
    } else if color == SUCCESS {
        palette.success
    } else if color == WARNING {
        palette.warning
    } else if color == DANGER {
        palette.danger
    } else if color == PURPLE {
        palette.purple
    } else if color == PANEL {
        palette.panel
    } else if color == BORDER {
        palette.border
    } else if color == Color::Rgb(8, 12, 16) {
        palette.canvas
    } else if color == Color::Rgb(13, 19, 26) {
        palette.panel
    } else if color == Color::Rgb(16, 24, 34) || color == Color::Rgb(20, 21, 24) {
        palette.code_bg
    } else {
        color
    }
}

fn parse_hex_color(value: &str) -> Option<Color> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let red = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let green = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let blue = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color::Rgb(red, green, blue))
}

impl AppState {
    /// Resolve the active theme palette. System follows the terminal defaults
    /// (Reset) so it stays visually distinct from the bundled dark palette.
    #[must_use]
    pub fn palette(&self) -> ThemePalette {
        let name = self.theme.theme_name.as_str();
        let mut palette = ThemePalette::for_name(name);
        if matches!(ThemeId::from_name(name), ThemeId::System) {
            palette.canvas = Color::Reset;
            palette.panel = Color::Reset;
            palette.border = Color::Reset;
            palette.text = Color::Reset;
            palette.muted = Color::Reset;
            palette.accent = Color::Reset;
            palette.success = Color::Reset;
            palette.warning = Color::Reset;
            palette.danger = Color::Reset;
            palette.purple = Color::Reset;
            palette.code_bg = Color::Reset;
        }
        palette
    }

    fn is_light_theme(&self) -> bool {
        self.theme_light || ThemePalette::is_light(&self.theme.theme_name)
    }

    fn repo_badge(&self) -> Option<String> {
        if self.discovered_repos.len() <= 1 {
            return None;
        }
        let active = self
            .selected_repo
            .as_deref()
            .and_then(|path| {
                self.discovered_repos
                    .iter()
                    .find(|repo| repo.path == path || repo.path.ends_with(path))
            })
            .or_else(|| self.discovered_repos.iter().find(|repo| repo.active))
            .or_else(|| self.discovered_repos.first());
        let branch = active
            .map(|repo| repo.branch.as_str())
            .filter(|branch| !branch.is_empty() && *branch != "not a git repo");
        Some(match branch {
            Some(branch) => format!("{} repos ▾ · {branch}", self.discovered_repos.len()),
            None => format!("{} repos ▾", self.discovered_repos.len()),
        })
    }

    /// Active environment as shown in the header, footer, and `/session`.
    pub fn environment_badge(&self) -> String {
        let cleaned = clean_remote_path(self.active_environment.trim());
        if cleaned.is_empty() || cleaned.eq_ignore_ascii_case("local") {
            return "Local".to_string();
        }
        let lower = cleaned.to_ascii_lowercase();
        if lower.starts_with("wsl://") {
            return format!("WSL:{}", cleaned[6..].trim_end_matches('/'));
        }
        if lower.starts_with("wsl:") {
            return format!("WSL:{}", &cleaned[4..]);
        }
        if lower.starts_with("ssh://") {
            return format!("SSH:{}", cleaned[6..].trim_end_matches('/'));
        }
        if lower.starts_with("ssh:") {
            return format!("SSH:{}", &cleaned[4..]);
        }
        if lower.starts_with("wsl-") {
            return format!("WSL:{}", &cleaned[4..]);
        }
        cleaned
    }

    fn update_badge(&self) -> Option<String> {
        let info = self.update_info.as_ref()?;
        if !info.available {
            return None;
        }
        let latest = info.latest.trim().trim_start_matches('v');
        Some(if latest.is_empty() {
            "↑ update".to_string()
        } else {
            format!("↑ v{latest}")
        })
    }

    /// Render the interface.
    pub fn render(&self, area: Rect, buffer: &mut Buffer) {
        let palette = self.palette();
        Block::default()
            .style(Style::default().fg(palette.text).bg(palette.canvas))
            .render(area, buffer);
        let show_swarm =
            self.swarm_open && self.swarm.is_some() && area.width >= 104 && area.height >= 24;
        let show_diff = self.diff_open && !self.diff.is_empty() && area.height >= 20;
        let show_approval = self.approval.is_some();
        let show_working = self.pending || self.animation.active();
        let diff_height = if show_diff {
            if area.height >= 28 { 7 } else { 5 }
        } else {
            0
        };
        let approval_height = if show_approval { 4 } else { 0 };
        let working_height = u16::from(show_working);
        let queue_height = u16::from(!self.queue.is_empty());
        let rows = Layout::vertical([
            Constraint::Length(4),
            Constraint::Min(6),
            Constraint::Length(diff_height),
            Constraint::Length(approval_height),
            Constraint::Length(queue_height),
            Constraint::Length(4),
            Constraint::Length(working_height),
            Constraint::Length(1),
        ])
        .split(area);
        self.render_header(rows[0], buffer);
        let swarm_width = if show_swarm {
            (area.width / 3).clamp(34, 44)
        } else {
            0
        };
        let main = Layout::horizontal([Constraint::Min(40), Constraint::Length(swarm_width)])
            .split(rows[1]);
        self.render_transcript(main[0], buffer);
        if show_swarm {
            self.render_swarm(main[1], buffer);
        }
        if show_diff {
            self.render_diff(rows[2], buffer);
        }
        if show_approval {
            self.render_approval(rows[3], buffer);
        }
        if queue_height > 0 {
            self.render_queue_strip(rows[4], buffer);
        }
        self.render_input(rows[5], buffer);
        if show_working {
            self.render_working(rows[6], buffer);
        }
        self.render_footer(rows[7], buffer);
        match self.mode {
            Mode::Palette | Mode::Slash => self.render_palette(area, buffer),
            Mode::ModelPicker => self.render_models(area, buffer),
            Mode::SessionTree => self.render_sessions(area, buffer),
            Mode::WorkspacePicker => self.render_workspaces(area, buffer),
            Mode::Memory => self.render_memory(area, buffer),
            Mode::Mcp => self.render_mcp(area, buffer),
            Mode::Automations => self.render_automations(area, buffer),
            Mode::Providers => self.render_providers_overlay(area, buffer),
            Mode::Plugins => self.render_plugins_overlay(area, buffer),
            Mode::Panels => self.render_panels_overlay(area, buffer),
            Mode::Notes => self.render_notes_overlay(area, buffer),
            Mode::Skills => self.render_skills_overlay(area, buffer),
            Mode::Usage => self.render_usage_overlay(area, buffer),
            Mode::ModePicker => self.render_mode_picker(area, buffer),
            Mode::RepoPicker => self.render_repo_picker(area, buffer),
            Mode::EnvPicker => self.render_env_picker(area, buffer),
            Mode::ThemePicker => self.render_theme_picker(area, buffer),
            Mode::Artifacts => self.render_artifacts(area, buffer),
            Mode::Importer => self.render_importer(area, buffer),
            Mode::Updates => self.render_updates(area, buffer),
            Mode::Setup => self.render_setup(area, buffer),
            Mode::Telemetry => self.render_telemetry(area, buffer),
            Mode::SessionInfo => self.render_session_info(area, buffer),
            Mode::Mention => self.render_mentions(area, buffer),
            Mode::Help => self.render_help(area, buffer),
            Mode::Chat => {}
        }
        self.apply_color_policy(area, buffer);
    }

    /// Resolve NO_COLOR/dumb, 16-color, and `/theme` light requests in one
    /// place, after the frame is composed. Colour is a rendering policy, not a
    /// scattering of `if` branches across every widget.
    fn apply_color_policy(&self, area: Rect, buffer: &mut Buffer) {
        let term = std::env::var("TERM").unwrap_or_default();
        let mono = std::env::var("NO_COLOR").is_ok_and(|v| !v.is_empty()) || term == "dumb";
        let ansi = mascot::ansi16();
        let palette = self.palette();
        let palette_is_light = ThemePalette::is_light(&self.theme.theme_name);
        let light = self.theme_light && !palette_is_light;
        for y in area.y..area.y.saturating_add(area.height) {
            for x in area.x..area.x.saturating_add(area.width) {
                let Some(cell) = buffer.cell_mut((x, y)) else {
                    continue;
                };
                if mono {
                    cell.fg = Color::Reset;
                    cell.bg = Color::Reset;
                    continue;
                }
                cell.fg = remap_palette(cell.fg, &palette);
                cell.bg = remap_palette(cell.bg, &palette);
                if ansi {
                    cell.fg = ansi_color(cell.fg);
                    cell.bg = ansi_color(cell.bg);
                }
                if light {
                    cell.fg = light_ink(cell.fg);
                    cell.bg = light_ground(cell.bg);
                }
                if cell.fg == Color::Reset && !matches!(palette.text, Color::Reset) {
                    cell.fg = if ansi {
                        ansi_color(palette.text)
                    } else {
                        palette.text
                    };
                }
                if cell.bg == Color::Reset && !matches!(palette.canvas, Color::Reset) {
                    cell.bg = if ansi {
                        ansi_color(palette.canvas)
                    } else {
                        palette.canvas
                    };
                }
            }
        }
    }

    fn render_header(&self, area: Rect, buffer: &mut Buffer) {
        let width = usize::from(area.width).max(24);
        let (state_label, glyph, state_color) = self.companion_state();
        let providers = self
            .providers
            .iter()
            .map(|provider| format!("{} {}", if provider.ready { "●" } else { "○" }, provider.id))
            .collect::<Vec<_>>()
            .join(" ");
        let swarm = self
            .swarm
            .as_ref()
            .map(|swarm| {
                format!(
                    "▲ {} · {} agents · {} conflict(s)",
                    swarm.status,
                    swarm.agents.len(),
                    swarm.conflicts.len()
                )
            })
            .unwrap_or_else(|| "swarm idle".to_string());
        let model_and_state = format!("{}  {}", short_model(&self.model), state_label);
        let mut brand = vec![Span::styled("  ", Style::default())];
        brand.extend(self.animation.wordmark());
        brand.push(Span::styled(
            format!(" {glyph}"),
            Style::default()
                .fg(state_color)
                .add_modifier(Modifier::BOLD),
        ));
        let header_badge = match self.locale {
            crate::Locale::En => "native coding-agent harness",
            crate::Locale::Tr => "yerel otonom kodlama ajanı",
        };
        brand.push(Span::styled(
            format!("  {header_badge}"),
            Style::default().fg(MUTED),
        ));
        brand.push(Span::styled(
            format!("  {}", fcode_protocol::PROTOCOL_VERSION),
            Style::default().fg(BORDER),
        ));
        if let Some(badge) = self.update_badge() {
            brand.push(Span::styled(
                format!("  {badge}"),
                Style::default().fg(WARNING).add_modifier(Modifier::BOLD),
            ));
        }
        if let Some(vertical) = &self.active_vertical {
            let color = self
                .active_vertical_accent
                .as_deref()
                .and_then(parse_hex_color)
                .unwrap_or(ACCENT);
            brand.push(Span::styled(
                format!("  ◆ {}", truncate(vertical, 24)),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ));
        }
        let branch_label = self
            .repo_badge()
            .unwrap_or_else(|| truncate(&self.branch, 18));
        let environment = self.environment_badge();
        let verification_badge = self.session.as_ref().map(|_| self.verification_badge());
        let verification_width = verification_badge
            .as_ref()
            .map_or(0, |(label, _)| 4 + label.chars().count());
        let mut session_line = vec![
            Span::styled(
                format!(
                    "  {}",
                    truncate(
                        &display_workspace_path(&self.workspace),
                        width.saturating_sub(48 + verification_width)
                    )
                ),
                Style::default().fg(TEXT),
            ),
            Span::styled(
                format!("  {}", truncate(&branch_label, 28)),
                Style::default().fg(PURPLE),
            ),
            Span::styled(format!("  {environment}"), Style::default().fg(ACCENT)),
            Span::styled(
                format!("  {}", self.session_status.replace('_', " ")),
                Style::default().fg(if self.pending { WARNING } else { SUCCESS }),
            ),
        ];
        if let Some((label, color)) = verification_badge {
            session_line.push(Span::styled(
                format!("  · {label}"),
                Style::default().fg(color),
            ));
        }
        let mut statusline = vec![
            Span::styled(
                format!("  {}", truncate(&model_and_state, width.saturating_sub(24))),
                Style::default().fg(state_color),
            ),
            Span::styled(
                format!("  {}", truncate(&providers, 20)),
                Style::default().fg(MUTED),
            ),
            Span::styled(
                format!("  {}", truncate(&swarm, 24)),
                Style::default().fg(PURPLE),
            ),
        ];
        for pill in &self.status_pills {
            let color = match pill.tone.as_str() {
                "accent" => ACCENT,
                "ok" => SUCCESS,
                "warn" => WARNING,
                "danger" => DANGER,
                _ => MUTED,
            };
            let label = truncate(&pill.label, 20);
            let badge = if pill.ok {
                format!("{}: {}", label, truncate(&pill.text, 24))
            } else {
                format!("{label}: unavailable")
            };
            statusline.push(Span::styled(
                format!("  ● {badge}"),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ));
        }
        let lines = vec![
            Line::from(brand),
            Line::from(session_line),
            Line::from(statusline),
        ];
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::BOTTOM)
                    .border_style(Style::default().fg(BORDER)),
            )
            .render(area, buffer);
    }

    pub(crate) fn transcript_lines(&self, width: usize) -> Vec<Line<'static>> {
        let width = width.saturating_sub(2).max(20);
        let mut lines = Vec::new();
        for (index, message) in self.messages.iter().enumerate() {
            lines.push(Line::from(""));
            // Only an assistant bubble can still be streaming: after a terminal
            // event the trailing message is an error or system note.
            let streaming = self.streaming_provisional
                && message.role == Role::Assistant
                && index + 1 == self.messages.len();
            let (role, color) = match message.role {
                Role::User => ("you", ACCENT),
                Role::Assistant => ("fcode", SUCCESS),
                Role::System => ("system", MUTED),
                Role::Error => ("error", DANGER),
            };
            let mut head = vec![
                Span::styled("  ▌ ", Style::default().fg(color)),
                Span::styled(
                    role.to_string(),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
            ];
            if let Some(model) = &message.model {
                head.push(Span::styled(
                    format!("  {model}"),
                    Style::default().fg(BORDER),
                ));
            }
            if let Some(usage) = &message.usage {
                head.push(Span::styled(
                    format!("  {usage}"),
                    Style::default().fg(BORDER),
                ));
            }
            if streaming {
                head.push(Span::styled("  streaming", Style::default().fg(MUTED)));
            }
            lines.push(Line::from(head));
            if let Some(reasoning) = &message.reasoning
                && !reasoning.trim().is_empty()
            {
                let marker = if message.reasoning_open { "▾" } else { "▸" };
                lines.push(Line::from(Span::styled(
                    format!("    {marker} thinking"),
                    Style::default().fg(MUTED),
                )));
                if message.reasoning_open {
                    for line in wrap(reasoning, width.saturating_sub(6)) {
                        lines.push(Line::from(Span::styled(
                            format!("      {line}"),
                            Style::default().fg(MUTED),
                        )));
                    }
                }
            }
            let base_style = if message.role == Role::Error {
                Style::default().fg(DANGER)
            } else if message.role == Role::System {
                Style::default().fg(MUTED)
            } else {
                Style::default().fg(TEXT)
            };
            for line in markdown_lines(&message.text, width.saturating_sub(4), base_style) {
                lines.push(line);
            }
            let mut index = 0;
            while index < message.tools.len() {
                let category = tool_category(&message.tools[index].tool);
                let mut end = index + 1;
                if !self.expanded_tool_groups {
                    while end < message.tools.len() {
                        let candidate = &message.tools[end];
                        let same = if category == ToolCategory::Other {
                            candidate.tool == message.tools[index].tool
                        } else {
                            tool_category(&candidate.tool) == category
                        };
                        if !same {
                            break;
                        }
                        end += 1;
                    }
                }
                let run = &message.tools[index..end];
                if run.len() > 1 && !self.expanded_tool_groups {
                    // One compact line per run: no stacked raw rows in scrollback.
                    let errors = run.iter().filter(|card| card.ok == Some(false)).count();
                    let mut summary = tool_group_summary(run);
                    if errors > 0 {
                        summary.push_str(&format!("  ({errors} error)"));
                    }
                    let color = if errors > 0 { DANGER } else { PURPLE };
                    lines.push(Line::from(vec![
                        Span::styled("    ▸ ", Style::default().fg(color)),
                        Span::styled(summary, Style::default().fg(TEXT)),
                        Span::styled("  · Ctrl+G expand", Style::default().fg(BORDER)),
                    ]));
                    index = end;
                    continue;
                }
                // A lone call (or every call when groups are expanded) keeps
                // the original detailed card.
                let tool = &run[0];
                let (badge, color) = match tool.ok {
                    Some(true) => ("✓", SUCCESS),
                    Some(false) => ("✗", DANGER),
                    None => ("…", WARNING),
                };
                lines.push(Line::from(vec![
                    Span::styled("    ⚙ ", Style::default().fg(PURPLE)),
                    Span::styled(
                        format!(
                            "{} {}",
                            tool.tool,
                            truncate(&friendly_path(&tool.target), width.saturating_sub(16))
                        ),
                        Style::default().fg(color),
                    ),
                    Span::styled(format!("  {badge}"), Style::default().fg(color)),
                ]));
                if let Some(true) = tool.ok
                    && let Some(first) = tool.output.lines().find(|line| !line.is_empty())
                {
                    lines.push(Line::from(Span::styled(
                        format!(
                            "      {}",
                            truncate(&clean_tool_output(first), width.saturating_sub(8))
                        ),
                        Style::default().fg(BORDER),
                    )));
                }
                index = end;
            }
        }
        lines
    }

    fn render_transcript(&self, area: Rect, buffer: &mut Buffer) {
        let inner_width = usize::from(area.width);
        let inner_height = usize::from(area.height.saturating_sub(2));
        if self.messages.is_empty() {
            self.render_welcome(area, buffer);
            return;
        }
        let lines = self.transcript_lines(inner_width);
        let max_offset = lines.len().saturating_sub(inner_height);
        let offset = if self.follow {
            max_offset
        } else {
            self.scroll.min(max_offset)
        };
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Conversation ")
                    .border_style(Style::default().fg(BORDER))
                    .title_style(Style::default().fg(MUTED)),
            )
            .scroll((u16::try_from(offset).unwrap_or(u16::MAX), 0))
            .render(area, buffer);
    }

    fn render_welcome(&self, area: Rect, buffer: &mut Buffer) {
        let (state_label, glyph, state_color) = self.companion_state();
        let expression = Expression::from_state(state_label);
        let theme = if self.is_light_theme() {
            mascot::ThemeMode::Light
        } else {
            mascot::ThemeMode::Dark
        };
        let scale = if area.height >= 34 && area.width >= 86 {
            1
        } else if area.height >= 18 {
            2
        } else {
            3
        };
        let compact = scale >= 2;
        let mut lines = mascot::lines_themed(expression, self.animation.tick, theme, compact);
        lines.push(Line::from(""));
        let mut title = vec![Span::styled("  ", Style::default())];
        title.extend(self.animation.wordmark());
        title.push(Span::styled("  ", Style::default()));
        title.push(Span::styled(self.t().tagline, Style::default().fg(MUTED)));
        lines.push(Line::from(title));
        // Canonical shared copy from fcode_brand (shared/brand-copy.json),
        // identical to Desktop. Never substitute local swarm marketing copy.
        lines.push(Line::from(Span::styled(
            truncate(
                self.welcome_subtitle(),
                usize::from(area.width).saturating_sub(4),
            ),
            Style::default().fg(MUTED),
        )));
        if area.width >= 60 {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("{glyph} {state_label}"),
                    Style::default().fg(state_color),
                ),
                Span::styled(
                    format!("  ·  {}  ·  {}", self.branch, short_model(&self.model)),
                    Style::default().fg(BORDER),
                ),
                Span::styled(
                    format!("  ·  {}", self.permission_mode),
                    Style::default().fg(PURPLE),
                ),
            ]));
        }
        if !compact {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                self.t().welcome_hint_1,
                Style::default().fg(TEXT),
            )));
            lines.push(Line::from(Span::styled(
                self.t().welcome_hint_2,
                Style::default().fg(MUTED),
            )));
        }
        let conv_title = if matches!(self.locale, crate::i18n::Locale::Tr) {
            " Sohbet "
        } else {
            " Conversation "
        };
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(conv_title)
                    .border_style(Style::default().fg(BORDER))
                    .title_style(Style::default().fg(MUTED)),
            )
            .render(area, buffer);
    }

    fn render_working(&self, area: Rect, buffer: &mut Buffer) {
        let palette = self.palette();
        Paragraph::new(Line::from(
            self.animation.working_line_with_locale(self.locale),
        ))
        .style(
            Style::default()
                .bg(if matches!(palette.code_bg, Color::Reset) {
                    Color::Reset
                } else {
                    palette.code_bg
                })
                .fg(palette.text),
        )
        .render(area, buffer);
    }

    fn render_swarm(&self, area: Rect, buffer: &mut Buffer) {
        let cap = usize::from(area.width).saturating_sub(6).max(12);
        let short = cap.saturating_sub(16).max(8);
        let Some(swarm) = &self.swarm else {
            Paragraph::new(self.t().no_swarm)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(format!(" {} ", self.t().swarm_title))
                        .border_style(Style::default().fg(BORDER)),
                )
                .render(area, buffer);
            return;
        };
        let mut lines = vec![
            Line::from(vec![
                Span::styled("goal  ", Style::default().fg(MUTED)),
                Span::styled(truncate(&swarm.goal, short), Style::default().fg(TEXT)),
            ]),
            Line::from(vec![
                Span::styled("state ", Style::default().fg(MUTED)),
                Span::styled(
                    swarm.status.clone(),
                    Style::default().fg(match swarm.status.as_str() {
                        "completed" => SUCCESS,
                        "failed" => DANGER,
                        _ => WARNING,
                    }),
                ),
                Span::styled(
                    format!("  {} tasks · {} events", swarm.plan_tasks, swarm.events),
                    Style::default().fg(BORDER),
                ),
            ]),
        ];
        if let Some(critic) = &swarm.critic {
            lines.push(Line::from(Span::styled(
                format!("critic {}", truncate(critic, short)),
                Style::default().fg(PURPLE),
            )));
        }
        lines.push(Line::from(""));
        for (index, agent) in swarm.agents.iter().enumerate() {
            let last = index + 1 == swarm.agents.len();
            let branch = if last { "└" } else { "├" };
            let color = match (agent.state.as_str(), agent.ok) {
                ("completed", Some(true)) => SUCCESS,
                ("failed", _) => DANGER,
                ("running", _) => WARNING,
                _ => MUTED,
            };
            lines.push(Line::from(vec![
                Span::styled(format!("{branch} "), Style::default().fg(BORDER)),
                Span::styled(
                    format!("{} ", agent.role),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{} ", agent.state), Style::default().fg(color)),
            ]));
            lines.push(Line::from(Span::styled(
                format!(
                    "  {}",
                    truncate(
                        &format!(
                            "{}{}",
                            short_model(&agent.model),
                            if agent.detail.is_empty() {
                                String::new()
                            } else {
                                format!(" · {}", truncate(&agent.detail, 20))
                            }
                        ),
                        cap,
                    )
                ),
                Style::default().fg(BORDER),
            )));
        }
        if !swarm.messages.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "agent messages",
                Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
            )));
            for message in swarm.messages.iter().rev().take(5).rev() {
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{} → {} ", message.from, message.to),
                        Style::default().fg(PURPLE),
                    ),
                    Span::styled(
                        truncate(&message.text.replace('\n', " "), cap.saturating_sub(14)),
                        Style::default().fg(TEXT),
                    ),
                ]));
            }
        }
        if !swarm.conflicts.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!("!! {} conflict(s)", swarm.conflicts.len()),
                Style::default().fg(DANGER).add_modifier(Modifier::BOLD),
            )));
            for path in swarm.conflicts.iter().take(2) {
                lines.push(Line::from(Span::styled(
                    format!("   {}", truncate(path, 28)),
                    Style::default().fg(DANGER),
                )));
            }
        }
        if !swarm.files.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!("{} file claim(s)", swarm.files.len()),
                Style::default().fg(MUTED),
            )));
            for path in swarm.files.iter().take(3) {
                lines.push(Line::from(Span::styled(
                    format!("   {}", truncate(path, 28)),
                    Style::default().fg(BORDER),
                )));
            }
        }
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Swarm ")
                    .border_style(Style::default().fg(BORDER))
                    .title_style(Style::default().fg(PURPLE)),
            )
            .wrap(Wrap { trim: true })
            .render(area, buffer);
    }

    fn render_diff(&self, area: Rect, buffer: &mut Buffer) {
        let lines = self
            .diff
            .iter()
            .map(|line| {
                let color = match line.marker {
                    '+' => SUCCESS,
                    '-' => DANGER,
                    _ => MUTED,
                };
                let old = line.old_line.map_or_else(String::new, |n| n.to_string());
                let new = line.new_line.map_or_else(String::new, |n| n.to_string());
                Line::from(Span::styled(
                    format!(
                        " {old:>3} {new:>3} {} {}",
                        line.marker,
                        truncate(
                            &clean_tool_output(&line.text),
                            usize::from(area.width).saturating_sub(15)
                        )
                    ),
                    Style::default().fg(color),
                ))
            })
            .collect::<Vec<_>>();
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Diff · review inline edit ")
                    .border_style(Style::default().fg(BORDER)),
            )
            .render(area, buffer);
    }

    fn render_approval(&self, area: Rect, buffer: &mut Buffer) {
        let Some(card) = &self.approval else {
            return;
        };
        let color = match card.state.as_str() {
            "approved" => SUCCESS,
            "denied" => DANGER,
            _ => WARNING,
        };
        let mut lines = vec![Line::from(vec![
            Span::styled(
                format!("{} · {}", card.kind, card.state),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("  {}", card.summary), Style::default().fg(TEXT)),
            Span::styled(
                format!("  id {}", truncate(&card.approval_id, 12)),
                Style::default().fg(BORDER),
            ),
        ])];
        if self.approval_inspect {
            let arguments = serde_json::to_string_pretty(&card.arguments)
                .unwrap_or_else(|_| card.arguments.to_string());
            lines.push(Line::from(Span::styled(
                truncate(
                    &arguments.replace('\n', " "),
                    usize::from(area.width).saturating_sub(6),
                ),
                Style::default().fg(WARNING),
            )));
        } else {
            lines.push(Line::from(Span::styled(
                format!(
                    "[a] {}   [s] {}   [d] {}   [i] {}",
                    self.t().approve_once,
                    self.t().approve_session,
                    self.t().deny,
                    self.t().inspect
                ),
                Style::default().fg(MUTED),
            )));
        }
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Approval required ")
                    .border_style(Style::default().fg(color)),
            )
            .render(area, buffer);
    }

    fn render_input(&self, area: Rect, buffer: &mut Buffer) {
        let width = usize::from(area.width).saturating_sub(4);
        let hint = if self.mode == Mode::Mention {
            match self.locale {
                crate::i18n::Locale::Tr => "yaz filtrele · ↑↓ seç · Tab/Enter ekle · Esc kapat",
                crate::i18n::Locale::En => {
                    "type to filter · ↑↓ select · Tab/Enter attach · Esc close"
                }
            }
        } else if self.pending {
            "agent is working · Ctrl+C cancels the foreground turn · Tab swarm"
        } else if self.input.starts_with('/') {
            "Enter run command · Esc close · ↑↓ select · /cd workspace"
        } else {
            self.t().prompt_placeholder
        };
        let chars = self.input.chars().collect::<Vec<_>>();
        let max = width.saturating_sub(6).max(8);
        let cursor = self.cursor.min(chars.len());
        let start = if chars.len() > max {
            cursor.saturating_sub(max / 2)
        } else {
            0
        };
        let end = (start + max).min(chars.len());
        let mut before = chars[start..cursor].iter().collect::<String>();
        let mut after = chars[cursor..end].iter().collect::<String>();
        if start > 0 {
            before.insert(0, '…');
        }
        if end < chars.len() {
            after.push('…');
        }
        let lines = vec![
            Line::from(vec![
                Span::styled(" ❯ ", Style::default().fg(ACCENT)),
                Span::styled(before, Style::default().fg(TEXT)),
                Span::styled(
                    "█",
                    Style::default().fg(ACCENT).add_modifier(Modifier::REVERSED),
                ),
                Span::styled(after, Style::default().fg(TEXT)),
            ]),
            Line::from(Span::styled(
                truncate(hint, width),
                Style::default().fg(BORDER),
            )),
        ];
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Prompt ")
                    .border_style(Style::default().fg(if self.pending { WARNING } else { BORDER }))
                    .title_style(Style::default().fg(MUTED)),
            )
            .render(area, buffer);
    }

    /// Compact single-line queue strip directly above the composer. The first
    /// follow-up is ellipsized to fit; extra prompts are counted, never stacked.
    fn render_queue_strip(&self, area: Rect, buffer: &mut Buffer) {
        let width = usize::from(area.width);
        let suffix = " · /steer /cancel";
        if let Some(first) = self.queue.first() {
            let extra = self.queue.len().saturating_sub(1);
            let extra_label = if extra > 0 {
                format!(" +{extra} more")
            } else {
                String::new()
            };
            let budget = width.saturating_sub("[queue] ".len() + suffix.len() + extra_label.len());
            let preview = truncate(&first.replace('\n', " "), budget);
            let line = Line::from(vec![
                Span::styled(
                    "[queue] ",
                    Style::default().fg(WARNING).add_modifier(Modifier::BOLD),
                ),
                Span::styled(preview, Style::default().fg(TEXT)),
                Span::styled(extra_label, Style::default().fg(MUTED)),
                Span::styled(suffix, Style::default().fg(BORDER)),
            ]);
            Paragraph::new(line).render(area, buffer);
        }
    }

    fn render_footer(&self, area: Rect, buffer: &mut Buffer) {
        let (state_label, _, _) = self.companion_state();
        let expression = Expression::from_state(state_label);
        let badge = mascot::status_badge(expression, self.animation.tick);
        let width = usize::from(area.width);
        let left = format!(" {} ", self.mode.label());
        let status = truncate(&self.status, width.saturating_sub(left.len() + 28));
        let mut spans = vec![
            Span::styled(left, Style::default().bg(PANEL).fg(ACCENT)),
            Span::styled(format!(" {status} "), Style::default().fg(MUTED)),
            Span::styled(
                format!("{} ", self.environment_badge()),
                Style::default().fg(ACCENT),
            ),
            Span::styled(
                format!("{} ", self.permission_mode),
                Style::default().fg(WARNING),
            ),
            badge,
        ];
        if let Some(update) = self.update_badge() {
            spans.push(Span::styled(
                format!(" {update} "),
                Style::default().fg(WARNING).add_modifier(Modifier::BOLD),
            ));
        }
        spans.push(Span::styled(
            truncate(&self.title, 24),
            Style::default().fg(BORDER),
        ));
        Paragraph::new(Line::from(spans)).render(area, buffer);
    }
}

pub fn clean_tool_output(value: &str) -> String {
    let mut text = fcode_protocol::normalize_display_path(value);
    let stripped = text.split_once('|').and_then(|(prefix, rest)| {
        (prefix.len() <= 12
            && prefix.contains('#')
            && prefix
                .split_once('#')
                .is_some_and(|(_, hash)| hash.chars().all(|ch| ch.is_ascii_hexdigit())))
        .then(|| rest.to_string())
    });
    if let Some(rest) = stripped {
        text = rest;
    }
    text
}

/// Clean a Windows/WSL remote path for display without touching the real
/// filesystem path semantics. Delegates to the shared `fcode-protocol`
/// normalizer so Desktop, daemon, and TUI display strings match.
#[must_use]
pub fn clean_remote_path(value: &str) -> String {
    fcode_protocol::normalize_display_path(value)
        .trim_end_matches('/')
        .to_string()
}

/// Privacy-preserving workspace label for headers and session cards.
///
/// Temp directories render as a neutral `/workspace/<name>` and personal home
/// directories as `~/<relative>` so screenshots and shared terminal output
/// never expose local usernames or random scratch paths.
#[must_use]
pub fn display_workspace_path(value: &str) -> String {
    let normalized = clean_remote_path(value);
    if normalized.is_empty() {
        return normalized;
    }
    if normalized.contains("://")
        || normalized.starts_with("wsl:")
        || normalized.starts_with("ssh:")
    {
        return normalized;
    }
    let slash = normalized.replace('\\', "/");
    let temp_prefixes = ["/tmp/", "/private/tmp/", "/var/tmp/"];
    if let Some(prefix) = temp_prefixes
        .iter()
        .find(|prefix| slash.starts_with(**prefix))
    {
        let tail = slash[prefix.len()..]
            .split('/')
            .rfind(|part| !part.is_empty())
            .unwrap_or("workspace");
        return format!("/workspace/{tail}");
    }
    if let Some(idx) = slash.find("/fcode-tui-visual.") {
        let rest = &slash[idx + 1..];
        let tail = rest
            .split('/')
            .rfind(|part| !part.is_empty())
            .unwrap_or("workspace");
        return format!("/workspace/{tail}");
    }
    for prefix in ["/home/", "/Users/"] {
        if let Some(rest) = slash.strip_prefix(prefix) {
            return match rest.split_once('/') {
                Some((_, tail)) if !tail.is_empty() => format!("~/{tail}"),
                _ => "~".to_string(),
            };
        }
    }
    if let Some(rest) = slash.strip_prefix("/root/") {
        return if rest.is_empty() {
            "~".to_string()
        } else {
            format!("~/{rest}")
        };
    }
    let lower = slash.to_ascii_lowercase();
    if lower.len() > 8 && lower.as_bytes().get(1) == Some(&b':') && lower[3..].starts_with("users/")
    {
        let rest = &slash[9..];
        return match rest.split_once('/') {
            Some((_, tail)) if !tail.is_empty() => format!("~/{tail}"),
            _ => "~".to_string(),
        };
    }
    normalized
}

/// Category used to collapse a run of consecutive tool calls into one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolCategory {
    Explore,
    Skill,
    Web,
    Command,
    Edit,
    Other,
}

fn tool_category(tool: &str) -> ToolCategory {
    match tool {
        "read_file" | "glob_files" | "search" | "list_dir" | "git_status" | "git_diff"
        | "git_log" => ToolCategory::Explore,
        "skill" => ToolCategory::Skill,
        "web_fetch" | "docs_lookup" => ToolCategory::Web,
        "run_command" | "project_diagnostics" => ToolCategory::Command,
        "edit_file" | "write_file" | "delete_file" => ToolCategory::Edit,
        _ => ToolCategory::Other,
    }
}

/// Compact summary for a run of tool calls sharing one category.
fn tool_group_summary(tools: &[ToolCard]) -> String {
    let first = &tools[0].tool;
    match tool_category(first) {
        ToolCategory::Explore => {
            let searches = tools.iter().filter(|card| card.tool == "search").count();
            let files = tools.len() - searches;
            format!("Explored {files} files, {searches} searches")
        }
        ToolCategory::Skill => format!(
            "Loaded {} skills",
            tools.iter().filter(|card| card.ok == Some(true)).count()
        ),
        ToolCategory::Web => format!("Fetched {} pages", tools.len()),
        ToolCategory::Command => format!("Ran {} commands", tools.len()),
        ToolCategory::Edit => format!("Edited {} files", tools.len()),
        ToolCategory::Other => format!("Called {first} {} times", tools.len()),
    }
}

/// Friendly path rendering for tool cards.
#[must_use]
pub fn friendly_path(value: &str) -> String {
    fcode_protocol::normalize_display_path(value)
}

fn split_ordered(line: &str) -> Option<(&str, &str)> {
    let (number, rest) = line.split_once(['.', ')'])?;
    if !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit()) {
        Some((number, rest.trim_start()))
    } else {
        None
    }
}

fn inline_spans(text: &str, base: Style) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut rest = text;
    let mut plain = String::new();
    let flush = |plain: &mut String, spans: &mut Vec<Span<'static>>| {
        if !plain.is_empty() {
            spans.push(Span::styled(std::mem::take(plain), base));
        }
    };
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
        {
            flush(&mut plain, &mut spans);
            spans.push(Span::styled(
                after[..end].to_string(),
                base.add_modifier(Modifier::BOLD),
            ));
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
        {
            flush(&mut plain, &mut spans);
            spans.push(Span::styled(
                after[..end].to_string(),
                Style::default().fg(ACCENT).bg(PANEL),
            ));
            rest = &after[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('[')
            && let Some(end) = after.find("](")
            && let Some(close) = after[end..].find(')')
        {
            flush(&mut plain, &mut spans);
            spans.push(Span::styled(
                after[..end].to_string(),
                base.add_modifier(Modifier::UNDERLINED),
            ));
            rest = &after[end + close + 1..];
            continue;
        }
        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            plain.push(ch);
            rest = chars.as_str();
        }
    }
    flush(&mut plain, &mut spans);
    spans
}

fn styled_markdown_line(
    content: &str,
    width: usize,
    base: Style,
    prefix: &str,
    continuation: &str,
) -> Vec<Line<'static>> {
    let spans = inline_spans(content, base);
    let mut out = Vec::new();
    let mut line = vec![Span::styled(
        prefix.to_string(),
        Style::default().fg(BORDER),
    )];
    let mut used = prefix.chars().count();
    let cont_width = continuation.chars().count();
    for span in spans {
        let style = span.style;
        for piece in span.content.split_inclusive(' ') {
            let piece_len = piece.chars().count();
            if used + piece_len > width && used > cont_width {
                out.push(Line::from(std::mem::take(&mut line)));
                line = vec![Span::styled(
                    continuation.to_string(),
                    Style::default().fg(BORDER),
                )];
                used = cont_width;
            }
            if piece_len > width.saturating_sub(cont_width) && used == cont_width {
                for ch in piece.chars() {
                    if used + 1 > width {
                        out.push(Line::from(std::mem::take(&mut line)));
                        line = vec![Span::styled(
                            continuation.to_string(),
                            Style::default().fg(BORDER),
                        )];
                        used = cont_width;
                    }
                    line.push(Span::styled(ch.to_string(), style));
                    used += 1;
                }
            } else {
                line.push(Span::styled(piece.to_string(), style));
                used += piece_len;
            }
        }
    }
    if !line.is_empty() {
        out.push(Line::from(line));
    }
    if out.is_empty() {
        out.push(Line::from(Span::styled(
            prefix.to_string(),
            Style::default().fg(BORDER),
        )));
    }
    out
}

fn is_table_separator(line: &str) -> bool {
    let cells = split_table_row(line);
    !cells.is_empty()
        && cells.iter().all(|cell| {
            !cell.is_empty()
                && cell.chars().all(|ch| matches!(ch, '-' | ':' | ' '))
                && cell.contains('-')
        })
}

fn split_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    trimmed
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

fn table_cell_spans(cell: &str, style: Style, width: usize) -> (usize, Vec<Span<'static>>) {
    let spans = inline_spans(cell, style);
    let len = spans
        .iter()
        .map(|span| span.content.chars().count())
        .sum::<usize>();
    if len <= width {
        return (len, spans);
    }
    let mut out = Vec::new();
    let mut used = 0;
    for span in spans {
        for ch in span.content.chars() {
            if used >= width {
                break;
            }
            out.push(Span::styled(ch.to_string(), span.style));
            used += 1;
        }
        if used >= width {
            break;
        }
    }
    (used, out)
}

fn table_border(widths: &[usize], left: char, middle: char, right: char) -> String {
    let mut text = String::from("    ");
    text.push(left);
    for (index, width) in widths.iter().enumerate() {
        text.push_str(&"─".repeat(width + 2));
        text.push(if index + 1 == widths.len() {
            right
        } else {
            middle
        });
    }
    text
}

fn table_row_line(cells: &[String], widths: &[usize], style: Style) -> Line<'static> {
    let border = Style::default().fg(BORDER);
    let mut spans = vec![Span::styled("    │", border)];
    for (index, width) in widths.iter().enumerate() {
        let cell = cells.get(index).map_or("", String::as_str);
        let (used, cell_spans) = table_cell_spans(cell, style, *width);
        spans.push(Span::styled(" ", border));
        spans.extend(cell_spans);
        spans.push(Span::styled(
            format!("{}│", " ".repeat(width.saturating_sub(used) + 1)),
            border,
        ));
    }
    Line::from(spans)
}

fn render_table(
    header: &[String],
    rows: &[Vec<String>],
    width: usize,
    base: Style,
) -> Vec<Line<'static>> {
    let columns = header
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    let mut widths = vec![3_usize; columns];
    for row in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)) {
        for (index, cell) in row.iter().enumerate().take(columns) {
            let len = inline_spans(cell, base)
                .iter()
                .map(|span| span.content.chars().count())
                .sum::<usize>();
            widths[index] = widths[index].max(len).min(28);
        }
    }
    let indent = 4_usize;
    let mut total = widths.iter().sum::<usize>() + 3 * columns + 1 + indent;
    while total > width {
        let Some((index, _)) = widths
            .iter()
            .enumerate()
            .filter(|(_, width)| **width > 3)
            .max_by_key(|(_, width)| **width)
        else {
            break;
        };
        widths[index] -= 1;
        total -= 1;
    }
    let border = Style::default().fg(BORDER);
    let mut out = vec![Line::from(Span::styled(
        table_border(&widths, '┌', '┬', '┐'),
        border,
    ))];
    out.push(table_row_line(
        header,
        &widths,
        base.add_modifier(Modifier::BOLD).fg(ACCENT),
    ));
    out.push(Line::from(Span::styled(
        table_border(&widths, '├', '┼', '┤'),
        border,
    )));
    for row in rows {
        out.push(table_row_line(row, &widths, base));
    }
    out.push(Line::from(Span::styled(
        table_border(&widths, '└', '┴', '┘'),
        border,
    )));
    out
}

fn is_code_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "let"
            | "mut"
            | "pub"
            | "use"
            | "mod"
            | "crate"
            | "struct"
            | "enum"
            | "trait"
            | "impl"
            | "for"
            | "while"
            | "loop"
            | "if"
            | "else"
            | "match"
            | "return"
            | "async"
            | "await"
            | "const"
            | "static"
            | "type"
            | "where"
            | "self"
            | "Self"
            | "super"
            | "true"
            | "false"
            | "None"
            | "Some"
            | "Ok"
            | "Err"
            | "new"
    )
}

fn code_spans(line: &str) -> Vec<Span<'static>> {
    let code = Style::default().fg(TEXT).bg(Color::Rgb(16, 24, 34));
    let keyword = Style::default()
        .fg(PURPLE)
        .bg(Color::Rgb(16, 24, 34))
        .add_modifier(Modifier::BOLD);
    let string = Style::default().fg(SUCCESS).bg(Color::Rgb(16, 24, 34));
    let number = Style::default().fg(WARNING).bg(Color::Rgb(16, 24, 34));
    let comment = Style::default().fg(MUTED).bg(Color::Rgb(16, 24, 34));
    let chars = line.chars().collect::<Vec<_>>();
    let mut spans = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if (ch == '/' && chars.get(index + 1) == Some(&'/'))
            || (ch == '#' && (index == 0 || chars[index - 1].is_whitespace()))
        {
            spans.push(Span::styled(
                chars[index..].iter().collect::<String>(),
                comment,
            ));
            break;
        }
        if matches!(ch, '"' | '\'' | '`') {
            let quote = ch;
            let start = index;
            index += 1;
            while index < chars.len() && chars[index] != quote {
                index += 1;
            }
            if index < chars.len() {
                index += 1;
            }
            spans.push(Span::styled(
                chars[start..index].iter().collect::<String>(),
                string,
            ));
            continue;
        }
        if ch.is_ascii_digit() {
            let start = index;
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric()
                    || matches!(chars[index], '.' | '_' | 'x' | 'X'))
            {
                index += 1;
            }
            spans.push(Span::styled(
                chars[start..index].iter().collect::<String>(),
                number,
            ));
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let start = index;
            while index < chars.len()
                && (chars[index].is_alphanumeric() || chars[index] == '_' || chars[index] == '!')
            {
                index += 1;
            }
            let word = chars[start..index].iter().collect::<String>();
            let style = if is_code_keyword(&word) {
                keyword
            } else if word.chars().next().is_some_and(char::is_uppercase) {
                Style::default().fg(ACCENT).bg(Color::Rgb(16, 24, 34))
            } else {
                code
            };
            spans.push(Span::styled(word, style));
            continue;
        }
        spans.push(Span::styled(ch.to_string(), code));
        index += 1;
    }
    if spans.is_empty() {
        spans.push(Span::styled(String::new(), code));
    }
    spans
}

pub(crate) fn markdown_lines(text: &str, width: usize, base: Style) -> Vec<Line<'static>> {
    let width = width.max(16);
    let mut out = Vec::new();
    let mut in_code = false;
    let mut language = String::new();
    let raw_lines = text.lines().collect::<Vec<_>>();
    let mut index = 0;
    while index < raw_lines.len() {
        let raw = raw_lines[index];
        let trimmed = raw.trim_end();
        let content = trimmed.trim_start();
        if content.starts_with("```") {
            if in_code {
                out.push(Line::from(Span::styled(
                    "    └─",
                    Style::default().fg(BORDER),
                )));
                in_code = false;
                language.clear();
            } else {
                in_code = true;
                language = content.trim_start_matches("```").trim().to_string();
                if language.is_empty() {
                    language = "text".to_string();
                }
                out.push(Line::from(vec![
                    Span::styled("    ┌─ ", Style::default().fg(BORDER)),
                    Span::styled(
                        language.clone(),
                        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                    ),
                ]));
            }
            index += 1;
            continue;
        }
        if in_code {
            for line in wrap(trimmed, width.saturating_sub(8)) {
                let mut spans = vec![Span::styled("    │ ", Style::default().fg(BORDER))];
                spans.extend(code_spans(&line));
                out.push(Line::from(spans));
            }
            index += 1;
            continue;
        }
        if content.is_empty() {
            out.push(Line::from(""));
            index += 1;
            continue;
        }
        if content.contains('|')
            && raw_lines
                .get(index + 1)
                .is_some_and(|line| is_table_separator(line))
        {
            let header = split_table_row(content);
            let mut rows = Vec::new();
            let mut next = index + 2;
            while next < raw_lines.len() {
                let line = raw_lines[next].trim();
                if line.is_empty() || !line.contains('|') {
                    break;
                }
                rows.push(split_table_row(line));
                next += 1;
            }
            out.extend(render_table(&header, &rows, width, base));
            index = next;
            continue;
        }
        if content == "---" || content == "***" {
            out.push(Line::from(Span::styled(
                "    ──────────────────────",
                Style::default().fg(BORDER),
            )));
            index += 1;
            continue;
        }
        if let Some(heading) = content.strip_prefix("### ") {
            out.extend(styled_markdown_line(
                heading,
                width,
                base.add_modifier(Modifier::BOLD),
                "    ",
                "    ",
            ));
            index += 1;
            continue;
        }
        if let Some(heading) = content.strip_prefix("## ") {
            out.extend(styled_markdown_line(
                heading,
                width,
                base.add_modifier(Modifier::BOLD).fg(ACCENT),
                "    ",
                "    ",
            ));
            index += 1;
            continue;
        }
        if let Some(heading) = content.strip_prefix("# ") {
            out.extend(styled_markdown_line(
                heading,
                width,
                base.add_modifier(Modifier::BOLD).fg(ACCENT),
                "    ",
                "    ",
            ));
            index += 1;
            continue;
        }
        if let Some(item) = content
            .strip_prefix("- [ ] ")
            .or_else(|| content.strip_prefix("* [ ] "))
        {
            out.extend(styled_markdown_line(item, width, base, "    ☐ ", "      "));
            index += 1;
            continue;
        }
        if let Some(item) = content
            .strip_prefix("- [x] ")
            .or_else(|| content.strip_prefix("- [X] "))
            .or_else(|| content.strip_prefix("* [x] "))
            .or_else(|| content.strip_prefix("* [X] "))
        {
            out.extend(styled_markdown_line(item, width, base, "    ☑ ", "      "));
            index += 1;
            continue;
        }
        if let Some(item) = content
            .strip_prefix("- ")
            .or_else(|| content.strip_prefix("* "))
            .or_else(|| content.strip_prefix("+ "))
        {
            out.extend(styled_markdown_line(item, width, base, "    • ", "      "));
            index += 1;
            continue;
        }
        if let Some((number, item)) = split_ordered(content) {
            out.extend(styled_markdown_line(
                item,
                width,
                base,
                &format!("    {number}. "),
                "       ",
            ));
            index += 1;
            continue;
        }
        if content.starts_with('>') {
            out.extend(styled_markdown_line(
                content.trim_start_matches('>').trim_start(),
                width,
                Style::default().fg(MUTED),
                "    │ ",
                "    │ ",
            ));
            index += 1;
            continue;
        }
        out.extend(styled_markdown_line(content, width, base, "    ", "    "));
        index += 1;
    }
    if in_code {
        out.push(Line::from(Span::styled(
            "    └─",
            Style::default().fg(BORDER),
        )));
    }
    out
}

pub(crate) fn window_offset(len: usize, selection: usize, visible: usize) -> usize {
    if len <= visible || visible == 0 {
        return 0;
    }
    selection.saturating_sub(visible / 2).min(len - visible)
}

pub fn draw(frame: &mut ratatui::Frame<'_>, state: &AppState) {
    state.render(frame.area(), frame.buffer_mut());
}

/// Human-readable mode label used by tests.
#[must_use]
pub fn mode_label(mode: Mode) -> &'static str {
    mode.label()
}

/// Alignment helper retained for snapshots.
#[must_use]
pub fn center_alignment() -> Alignment {
    Alignment::Center
}

/// Panel color used by desktop/TUI design parity tests.
#[must_use]
pub fn panel_color() -> Color {
    PANEL
}

/// Border color used by desktop/TUI design parity tests.
#[must_use]
pub fn border_color() -> Color {
    BORDER
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_policy_removes_truecolor_from_text_and_background() {
        for color in [TEXT, MUTED, BORDER, ACCENT, WARNING, DANGER, PANEL] {
            assert!(!matches!(ansi_color(color), Color::Rgb(..)), "{color:?}");
        }
        assert_eq!(ansi_color(Color::Rgb(255, 59, 48)), Color::Red);
        assert_eq!(ansi_color(Color::Rgb(245, 196, 81)), Color::Yellow);
    }

    #[test]
    fn welcome_render_has_no_ellipsis_or_path_leak_at_1200x720_terminal_size() {
        let mut state = AppState {
            workspace: "/tmp/fcode-tui-visual.abcd/acme-api".to_string(),
            branch: "main".to_string(),
            model: "mock/acme-model".to_string(),
            session_status: "draft".to_string(),
            status: "draft workspace · a session is created on the first message".to_string(),
            ..AppState::default()
        };
        state.locale = crate::Locale::En;
        let area = Rect::new(0, 0, 114, 35);
        let mut buffer = Buffer::empty(area);
        state.render(area, &mut buffer);
        let mut text = String::new();
        for y in area.y..area.y + area.height {
            for x in area.x..area.x + area.width {
                if let Some(cell) = buffer.cell((x, y)) {
                    text.push_str(cell.symbol());
                }
            }
            text.push('\n');
        }
        assert!(text.contains("/workspace/acme-api"), "{text}");
        assert!(
            text.contains("Native Rust coding harness. Search, plan, edit with anchored hashes, and run tools locally."),
            "{text}"
        );
        assert!(
            text.contains("draft workspace · a session is created on the first message"),
            "{text}"
        );
        // The prompt placeholder intentionally ends with an ellipsis; any
        // additional ellipsis would indicate a truncated welcome/footer line.
        assert_eq!(
            text.matches('…').count(),
            1,
            "welcome frame truncated text: {text}"
        );
    }

    #[test]
    fn workspace_display_redacts_temp_and_home_paths() {
        assert_eq!(
            display_workspace_path("/tmp/fcode-tui-visual.abcd/acme-api"),
            "/workspace/acme-api"
        );
        assert_eq!(
            display_workspace_path("/home/example/acme-api"),
            "~/acme-api"
        );
        assert_eq!(
            display_workspace_path(r"C:\Users\example\acme-api"),
            "~/acme-api"
        );
        assert_eq!(
            display_workspace_path("/workspace/acme-api"),
            "/workspace/acme-api"
        );
    }

    #[test]
    fn skill_group_summary_counts_only_successful_loads() {
        let card = |ok: Option<bool>| ToolCard {
            call_id: "call-skill".to_string(),
            tool: "skill".to_string(),
            target: "review".to_string(),
            ok,
            output: String::new(),
        };
        let tools = [
            card(Some(true)),
            card(Some(false)),
            card(None),
            card(Some(true)),
        ];
        assert_eq!(tool_group_summary(&tools), "Loaded 2 skills");
        assert_eq!(
            tool_group_summary(&[card(Some(false)), card(None)]),
            "Loaded 0 skills"
        );
    }

    #[test]
    fn status_pills_render_in_header_and_bad_payloads_fail_closed() {
        let mut state = AppState {
            model: "mock/model".to_string(),
            status: "ready".to_string(),
            ..AppState::default()
        };
        state.locale = crate::Locale::En;
        state.apply_status_pills_payload(&serde_json::json!({
            "status_pills": [
                {"id": "health", "label": "Health", "tone": "ok", "ok": true, "text": "healthy"},
                {"id": "broken", "label": "Broken", "tone": "danger", "ok": false, "text": null, "error": "invalid JSON"}
            ]
        }));
        assert_eq!(state.status_pills.len(), 2);
        assert!(state.status_pills_error.is_none());

        let render = |state: &AppState| {
            let area = Rect::new(0, 0, 140, 35);
            let mut buffer = Buffer::empty(area);
            state.render(area, &mut buffer);
            let mut text = String::new();
            for y in area.y..area.y + area.height {
                for x in area.x..area.x + area.width {
                    if let Some(cell) = buffer.cell((x, y)) {
                        text.push_str(cell.symbol());
                    }
                }
                text.push('\n');
            }
            text
        };
        let healthy = render(&state);
        assert!(healthy.contains("Health: healthy"), "{healthy}");
        assert!(healthy.contains("Broken: unavailable"), "{healthy}");

        // A malformed payload clears stale pills and never breaks rendering.
        state.apply_status_pills_payload(&serde_json::json!({
            "status_pills": [{"id": "bad", "label": "Bad", "ok": "yes"}]
        }));
        assert!(state.status_pills.is_empty());
        assert!(state.status_pills_error.is_some());
        let malformed = render(&state);
        assert!(!malformed.contains("Health: healthy"), "{malformed}");

        // An oversized payload is rejected before parsing individual entries.
        state.apply_status_pills_payload(&serde_json::json!({
            "status_pills": [{
                "id": "huge",
                "label": "Huge",
                "tone": "danger",
                "ok": true,
                "text": "X".repeat(20_000)
            }]
        }));
        assert!(state.status_pills.is_empty());
        assert!(
            state
                .status_pills_error
                .as_deref()
                .is_some_and(|error| error.contains("exceeds")),
            "{:?}",
            state.status_pills_error
        );
        let oversized = render(&state);
        assert!(!oversized.contains("XXXX"), "{oversized}");
    }

    #[test]
    fn light_policy_maps_dark_panels_to_paper_and_light_ink_to_dark() {
        let ground = light_ground(PANEL);
        assert!(!matches!(ground, Color::Rgb(24, 34, 46)));
        assert!(
            matches!(ground, Color::Rgb(r, g, b) if r > 200 && g > 200 && b > 200),
            "{ground:?}"
        );
        let ink = light_ink(TEXT);
        assert!(
            matches!(ink, Color::Rgb(r, g, b) if r < 80 && g < 80 && b < 80),
            "{ink:?}"
        );
    }
}
