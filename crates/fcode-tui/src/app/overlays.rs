// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Modal overlays: command palette, model picker, sessions, workspaces,
//! memory, MCP, help, and the approval/diff cards.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget, Wrap};

use super::commands::{COMMANDS, KEYBINDINGS};
use super::render::window_offset;
use super::state::truncate;
use super::state::*;
use super::themes::ThemePalette;

/// Session permission modes shown by the interactive `/mode` picker.
pub const MODE_CHOICES: &[&str] = &["ask", "plan", "auto-edit", "swarm-auto"];

/// All theme choices shown by the interactive `/theme` picker.
pub const THEME_CHOICES: &[(&str, &str)] = &[
    ("dark", "Obsidian Dark"),
    ("light", "Paper Light"),
    ("tokyo-night", "Tokyo Night"),
    ("catppuccin-mocha", "Catppuccin Mocha"),
    ("gruvbox-dark", "Gruvbox Dark"),
    ("nord", "Nord"),
    ("dracula", "Dracula"),
    ("solarized-light", "Solarized Light"),
    ("system", "System"),
];

fn mode_description(mode: &str, is_tr: bool) -> &'static str {
    match (mode, is_tr) {
        ("ask", false) => "ask before every mutating tool call",
        ("ask", true) => "her değiştirici araç çağrısından önce sor",
        ("plan", false) => "read-only planning, no edits or shell",
        ("plan", true) => "salt okunur planlama, düzenleme veya kabuk yok",
        ("auto-edit", false) => "auto-apply edits, still confirm shell",
        ("auto-edit", true) => "düzenlemeleri otomatik uygula, kabuğu yine onayla",
        ("swarm-auto", false) => "bounded autonomous swarm workers",
        ("swarm-auto", true) => "sınırlandırılmış otonom sürü çalışanları",
        _ => "",
    }
}

impl AppState {
    fn overlay(&self, area: Rect, height: u16, buffer: &mut Buffer) -> Rect {
        let palette = self.palette();
        let width = area.width.saturating_sub(8).min(72);
        let height = height.min(area.height.saturating_sub(4));
        let x = area.x + (area.width.saturating_sub(width)) / 2;
        let y = area.y + (area.height.saturating_sub(height)) / 2;
        let rect = Rect::new(x, y, width, height);
        Clear.render(rect, buffer);
        Block::default()
            .style(Style::default().bg(palette.panel).fg(palette.text))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(palette.accent))
            .render(rect, buffer);
        rect
    }

    pub fn render_palette(&self, area: Rect, buffer: &mut Buffer) {
        let matches = self.slash_matches();
        let rect = self.overlay(
            area,
            u16::try_from(matches.len() + 2).unwrap_or(12).min(16),
            buffer,
        );
        let mut lines = Vec::new();
        let visible = usize::from(rect.height.saturating_sub(2));
        let offset = window_offset(matches.len(), self.selection, visible);
        for (index, command) in matches.iter().enumerate().skip(offset).take(visible) {
            let selected = index == self.selection;
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {} ", command.name),
                    Style::default()
                        .fg(if selected { ACCENT } else { TEXT })
                        .add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(command.help.to_string(), Style::default().fg(MUTED)),
            ]));
        }
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(if is_tr {
                        " Komutlar · Enter seç · Esc kapat "
                    } else {
                        " Commands · Enter select · Esc close "
                    })
                    .border_style(Style::default().fg(ACCENT)),
            )
            .render(rect, buffer);
    }

    pub fn render_models(&self, area: Rect, buffer: &mut Buffer) {
        let models = self
            .models
            .iter()
            .filter(|model| model.capability == "chat")
            .collect::<Vec<_>>();
        let height = u16::try_from(models.len() + 2).unwrap_or(12).min(18);
        let rect = self.overlay(area, height, buffer);
        let visible = usize::from(rect.height.saturating_sub(2));
        let offset = window_offset(models.len(), self.selection, visible);
        let lines = models
            .iter()
            .enumerate()
            .skip(offset)
            .take(visible)
            .map(|(index, model)| {
                let selected = index == self.selection;
                Line::from(vec![
                    Span::styled(
                        format!(" {} ", if model.ready { "●" } else { "○" }),
                        Style::default().fg(if model.ready { SUCCESS } else { BORDER }),
                    ),
                    Span::styled(
                        truncate(&model.route, usize::from(rect.width).saturating_sub(5)),
                        Style::default()
                            .fg(if selected { ACCENT } else { TEXT })
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ])
            })
            .collect::<Vec<_>>();
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(if is_tr {
                        " Model değiştir · Enter uygula · Esc kapat "
                    } else {
                        " Switch model · Enter apply · Esc close "
                    })
                    .border_style(Style::default().fg(ACCENT)),
            )
            .render(rect, buffer);
    }

    pub fn render_sessions(&self, area: Rect, buffer: &mut Buffer) {
        let height = u16::try_from(self.sessions.len() + 2).unwrap_or(12).min(20);
        let rect = self.overlay(area, height, buffer);
        let visible = usize::from(rect.height.saturating_sub(2));
        let offset = window_offset(self.sessions.len(), self.selection, visible);
        let lines = self
            .sessions
            .iter()
            .enumerate()
            .skip(offset)
            .take(visible)
            .map(|(index, session)| {
                let selected = index == self.selection;
                let branch = if session.parent.is_some() {
                    "└─ "
                } else {
                    ""
                };
                Line::from(vec![
                    Span::styled(format!(" {branch}"), Style::default().fg(BORDER)),
                    Span::styled(
                        format!(
                            "{}  {:<8} {:<9} {}",
                            &session.id[..8.min(session.id.len())],
                            if session.id == self.session.clone().unwrap_or_default() {
                                "active"
                            } else {
                                ""
                            },
                            session.status,
                            truncate(&session.title, 34)
                        ),
                        Style::default()
                            .fg(if selected { ACCENT } else { TEXT })
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ])
            })
            .collect::<Vec<_>>();
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(if is_tr {
                        " Oturum ağacı · Enter geç · b dallan · Esc kapat "
                    } else {
                        " Session tree · Enter switch · b branch · Esc close "
                    })
                    .border_style(Style::default().fg(ACCENT)),
            )
            .render(rect, buffer);
    }

    pub fn render_workspaces(&self, area: Rect, buffer: &mut Buffer) {
        let height = u16::try_from(self.dir_entries.len() + 4)
            .unwrap_or(16)
            .clamp(8, 20);
        let rect = self.overlay(area, height, buffer);
        let mut lines = vec![Line::from(Span::styled(
            format!(
                " {}",
                truncate(
                    &super::render::clean_remote_path(&self.dir_path),
                    usize::from(rect.width).saturating_sub(6)
                )
            ),
            Style::default().fg(ACCENT),
        ))];
        let visible = usize::from(rect.height.saturating_sub(4));
        let offset = window_offset(self.dir_entries.len(), self.dir_selection, visible);
        for (index, entry) in self
            .dir_entries
            .iter()
            .enumerate()
            .skip(offset)
            .take(visible)
        {
            let selected = index == self.dir_selection;
            let is_open = entry.starts_with("[ open");
            lines.push(Line::from(vec![
                Span::styled(
                    if selected { " ▸ " } else { "   " },
                    Style::default().fg(ACCENT),
                ),
                Span::styled(
                    entry.clone(),
                    Style::default()
                        .fg(if is_open {
                            SUCCESS
                        } else if selected {
                            TEXT
                        } else {
                            MUTED
                        })
                        .add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ]));
        }
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            if is_tr {
                " Enter gir/seç · Backspace üst klasör · Esc iptal "
            } else {
                " Enter enter/select · Backspace parent · Esc cancel "
            },
            Style::default().fg(BORDER),
        )));
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(if is_tr {
                        " Çalışma alanı aç · /cd "
                    } else {
                        " Open workspace · /cd "
                    })
                    .border_style(Style::default().fg(ACCENT)),
            )
            .render(rect, buffer);
    }

    pub fn render_memory(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let rect = self.overlay(area, 14, buffer);
        let lines = if self.memory.is_empty() {
            vec![Line::from(Span::styled(
                if is_tr {
                    "bellek yüklenmedi · /memory remember <metin>"
                } else {
                    "no memory loaded · /memory remember <text>"
                },
                Style::default().fg(MUTED),
            ))]
        } else {
            self.memory
                .iter()
                .take(10)
                .map(|item| Line::from(Span::styled(item.clone(), Style::default().fg(TEXT))))
                .collect()
        };
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(if is_tr {
                        " CoALA bellek · Esc kapat "
                    } else {
                        " CoALA memory · Esc close "
                    })
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: true })
            .render(rect, buffer);
    }

    pub fn render_mcp(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let presets = fcode_mcp::Preset::all();
        let live_servers = self
            .session_mcp
            .as_ref()
            .and_then(|view| view["servers"].as_array())
            .cloned()
            .unwrap_or_default();
        let live_tools = self
            .session_mcp
            .as_ref()
            .and_then(|view| view["tool_count"].as_u64())
            .unwrap_or(0);
        let height = u16::try_from(presets.len() + self.mcp.len() + live_servers.len() * 2 + 11)
            .unwrap_or(18)
            .clamp(12, 28);
        let rect = self.overlay(area, height, buffer);
        let mut lines = Vec::new();
        lines.push(Line::from(Span::styled(
            if is_tr {
                format!(" Canlı oturum MCP · {live_tools} araç")
            } else {
                format!(" Live session MCP · {live_tools} tools")
            },
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )));
        if self.session.is_none() {
            lines.push(Line::from(Span::styled(
                if is_tr {
                    "  etkin oturum yok"
                } else {
                    "  no active session"
                },
                Style::default().fg(MUTED),
            )));
        } else if live_servers.is_empty() {
            lines.push(Line::from(Span::styled(
                if is_tr {
                    "  dış MCP sunucusu bağlı değil"
                } else {
                    "  no external MCP servers connected"
                },
                Style::default().fg(MUTED),
            )));
        } else {
            for server in &live_servers {
                let name = server["name"].as_str().unwrap_or("mcp");
                let status = server["status"].as_str().unwrap_or("connected");
                if status == "error" {
                    let error_text = server["error"].as_str().unwrap_or("unavailable");
                    lines.push(Line::from(vec![
                        Span::styled("  × ", Style::default().fg(DANGER)),
                        Span::styled(
                            format!("{name} "),
                            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            if is_tr { "hata" } else { "error" },
                            Style::default().fg(DANGER),
                        ),
                    ]));
                    lines.push(Line::from(Span::styled(
                        format!("      {error_text}"),
                        Style::default().fg(MUTED),
                    )));
                    continue;
                }
                let transport = server["transport"].as_str().unwrap_or("stdio");
                let trusted = if server["trusted"].as_bool().unwrap_or(false) {
                    if is_tr { "güvenilir" } else { "trusted" }
                } else if is_tr {
                    "güvensiz"
                } else {
                    "untrusted"
                };
                let tools = server["namespaced_tools"]
                    .as_array()
                    .or_else(|| server["tools"].as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|value| value.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(Line::from(vec![
                    Span::styled("  ● ", Style::default().fg(SUCCESS)),
                    Span::styled(
                        format!("{name} "),
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("{transport} · {trusted}"),
                        Style::default().fg(MUTED),
                    ),
                ]));
                if !tools.is_empty() {
                    lines.push(Line::from(Span::styled(
                        format!("      {tools}"),
                        Style::default().fg(MUTED),
                    )));
                }
            }
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            if is_tr {
                format!(" {} yerleşik dahili MCP etkin", presets.len())
            } else {
                format!(" {} bundled internal MCPs active", presets.len())
            },
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )));
        for preset in presets {
            let name = preset.as_str();
            lines.push(Line::from(vec![
                Span::styled("  ● ", Style::default().fg(SUCCESS)),
                Span::styled(
                    format!("{name:<20}"),
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{}  native  ", if is_tr { "açık" } else { "on" }),
                    Style::default().fg(SUCCESS),
                ),
                Span::styled(preset.description().to_string(), Style::default().fg(MUTED)),
            ]));
        }
        let extras = self
            .mcp
            .iter()
            .filter(|row| !presets.iter().any(|preset| row.contains(preset.as_str())))
            .collect::<Vec<_>>();
        if !extras.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                if is_tr {
                    "yapılandırılmış sunucular"
                } else {
                    "configured servers"
                },
                Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
            )));
            for row in extras {
                lines.push(Line::from(Span::styled(
                    format!("  {row}"),
                    Style::default().fg(TEXT),
                )));
            }
        } else {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                if is_tr {
                    " özel sunucu eklemek için: fcode mcp add <ad> --command <komut>"
                } else {
                    " add a custom server: fcode mcp add <name> --command <cmd>"
                },
                Style::default().fg(BORDER),
            )));
        }
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(if is_tr {
                        " MCP · 6 yerleşik dahili · Esc kapat "
                    } else {
                        " MCP · 6 bundled internal · Esc close "
                    })
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false })
            .render(rect, buffer);
    }

    pub fn render_mentions(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let query = super::mentions::mention_query(&self.input, self.cursor).unwrap_or_default();
        let matches = super::mentions::fuzzy_match_files(&self.mention_files, &query, 200);
        let height = u16::try_from(matches.len().min(12) + 3)
            .unwrap_or(14)
            .clamp(5, 15);
        let rect = self.overlay(area, height, buffer);
        let visible = usize::from(rect.height.saturating_sub(3)).max(1);
        let selected = self.selection.min(matches.len().saturating_sub(1));
        let offset = window_offset(matches.len(), selected, visible);
        let mut lines = vec![Line::from(Span::styled(
            format!(" @{query}"),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))];
        if matches.is_empty() {
            let hint = if self.mention_loading {
                if is_tr {
                    "dosyalar yükleniyor…"
                } else {
                    "loading files…"
                }
            } else if is_tr {
                "eşleşen dosya yok"
            } else {
                "no matching files"
            };
            lines.push(Line::from(Span::styled(
                format!("  {hint}"),
                Style::default().fg(MUTED),
            )));
        } else {
            for (index, file) in matches.iter().enumerate().skip(offset).take(visible) {
                let active = index == selected;
                lines.push(Line::from(vec![
                    Span::styled(
                        if active { " ▸ " } else { "   " },
                        Style::default().fg(ACCENT),
                    ),
                    Span::styled(
                        format!("@{file}"),
                        Style::default()
                            .fg(if active { ACCENT } else { TEXT })
                            .add_modifier(if active {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ]));
            }
        }
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(if is_tr {
                        " Dosyalar · Tab/Enter ekle · Esc kapat "
                    } else {
                        " Files · Tab/Enter attach · Esc close "
                    })
                    .border_style(Style::default().fg(ACCENT)),
            )
            .render(rect, buffer);
    }

    pub fn render_help(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let query = self.help_query.to_ascii_lowercase();
        let rect = self.overlay(area, area.height.saturating_sub(4).min(30), buffer);
        let mut lines = vec![Line::from(Span::styled(
            format!(
                "{}{}",
                if is_tr {
                    "tuşlar · filtrelemek için yazın"
                } else {
                    "keys · type to filter"
                },
                if query.is_empty() {
                    String::new()
                } else {
                    format!(" · `{query}`")
                }
            ),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))];
        for (keys, help) in KEYBINDINGS {
            if query.is_empty()
                || keys.to_ascii_lowercase().contains(&query)
                || help.to_ascii_lowercase().contains(&query)
            {
                lines.push(Line::from(vec![
                    Span::styled(format!("  {keys:<22}"), Style::default().fg(TEXT)),
                    Span::styled(*help, Style::default().fg(MUTED)),
                ]));
            }
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            if is_tr { "komutlar" } else { "commands" },
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )));
        for command in COMMANDS {
            if query.is_empty()
                || command.name.contains(&query)
                || command.help.to_ascii_lowercase().contains(&query)
            {
                lines.push(Line::from(vec![
                    Span::styled(format!("  {:<14}", command.name), Style::default().fg(TEXT)),
                    Span::styled(command.help, Style::default().fg(MUTED)),
                ]));
            }
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            if is_tr {
                "Enter gönder · Esc kapat/durdur · Tab swarm · Shift+Tab izinler · Ctrl+N taslak · Ctrl+L yenile"
            } else {
                "Enter send · Esc close/stop · Tab swarm · Shift+Tab permissions · Ctrl+N draft · Ctrl+L redraw"
            },
            Style::default().fg(BORDER),
        )));
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(
                        " {} · {} ",
                        self.t().help_title,
                        if is_tr { "Esc kapat" } else { "Esc close" }
                    ))
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false })
            .render(rect, buffer);
    }

    fn render_list_overlay(
        &self,
        title: &str,
        empty_hint: &str,
        rows: &[String],
        area: Rect,
        buffer: &mut Buffer,
    ) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let rect = self.overlay(area, 16, buffer);
        let lines: Vec<Line<'_>> = if rows.is_empty() {
            vec![Line::from(Span::styled(
                empty_hint.to_string(),
                Style::default().fg(MUTED),
            ))]
        } else {
            rows.iter()
                .map(|r| {
                    let color = if r.contains("error:") || r.contains("failed:") {
                        DANGER
                    } else {
                        TEXT
                    };
                    Line::from(Span::styled(r.clone(), Style::default().fg(color)))
                })
                .collect()
        };
        let scroll = u16::try_from(self.scroll).unwrap_or(u16::MAX);
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(
                        " {title} · {} ",
                        if is_tr {
                            "Esc kapat · ↑↓ kaydır"
                        } else {
                            "Esc close · ↑↓ scroll"
                        }
                    ))
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: true })
            .scroll((scroll, 0))
            .render(rect, buffer);
    }

    pub fn render_automations(&self, area: Rect, buffer: &mut Buffer) {
        self.render_list_overlay(
            self.t().automations_title,
            self.t().nl_automation_hint,
            &self.automations_rows,
            area,
            buffer,
        );
    }

    pub fn render_providers_overlay(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let fallback: Vec<String> = self
            .providers
            .iter()
            .map(|p| {
                format!(
                    "{} {}  ({})",
                    if p.ready { "●" } else { "○" },
                    p.id,
                    if p.builtin {
                        if is_tr { "yerleşik" } else { "builtin" }
                    } else if is_tr {
                        "özel"
                    } else {
                        "custom"
                    }
                )
            })
            .collect();
        let rows = if self.providers_rows.is_empty() {
            &fallback
        } else {
            &self.providers_rows
        };
        self.render_list_overlay(
            self.t().providers_title,
            if is_tr {
                "yenilemek için `fcode providers add` veya `/providers` çalıştırın"
            } else {
                "run `fcode providers add` or `/providers` to refresh"
            },
            rows,
            area,
            buffer,
        );
    }

    pub fn render_plugins_overlay(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        self.render_list_overlay(
            self.t().plugins_title,
            if is_tr {
                "yüklü Cordis eklentisi yok · `fcode plugins create <ad>` çalıştırın"
            } else {
                "no Cordis plugins loaded · run `fcode plugins create <name>`"
            },
            &self.plugins_rows,
            area,
            buffer,
        );
    }

    pub fn render_panels_overlay(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let rows = if self.panels_rows.is_empty() {
            vec![if is_tr {
                "etkin vertical panel yok · /vertical ile bir paket etkinleştirin".to_string()
            } else {
                "no active vertical panels · activate a pack with /vertical <id>".to_string()
            }]
        } else {
            self.panels_rows.clone()
        };
        self.render_list_overlay(
            if is_tr {
                "Dikey Paneller"
            } else {
                "Vertical Panels"
            },
            if is_tr {
                "bildirimsel panel verisi · Esc kapatır"
            } else {
                "declarative panel data · Esc closes"
            },
            &rows,
            area,
            buffer,
        );
    }

    pub fn render_notes_overlay(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let rows = if self.notes_rows.is_empty() {
            vec![if is_tr {
                "not yok · /note <başlık> ekleyin".to_string()
            } else {
                "no notes · add one with /note <title>".to_string()
            }]
        } else {
            self.notes_rows.clone()
        };
        self.render_list_overlay(
            if is_tr {
                "Oturum Notları"
            } else {
                "Session Notes"
            },
            if is_tr {
                "bu oturuma ait notlar · Esc kapatır"
            } else {
                "notes for this session · Esc closes"
            },
            &rows,
            area,
            buffer,
        );
    }

    pub fn render_skills_overlay(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let rows = if self.skills_rows.is_empty() {
            vec![if is_tr {
                "yetenek bulunamadı · .fcode/skills/<ad>/SKILL.md ekleyin".to_string()
            } else {
                "no skills found · add .fcode/skills/<name>/SKILL.md".to_string()
            }]
        } else {
            self.skills_rows.clone()
        };
        self.render_list_overlay(
            if is_tr { "Yetenekler" } else { "Skills" },
            if is_tr {
                "yerleşik, genel ve çalışma alanı yetenekleri"
            } else {
                "built-in, global, and workspace capabilities"
            },
            &rows,
            area,
            buffer,
        );
    }

    pub fn render_usage_overlay(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let fallback = vec![format!(
            "{}: {} · {}: {}",
            if is_tr { "jetonlar" } else { "tokens" },
            self.animation.tokens,
            if is_tr { "süre" } else { "elapsed" },
            self.animation.elapsed_label()
        )];
        let rows = if self.usage_rows.is_empty() {
            &fallback
        } else {
            &self.usage_rows
        };
        self.render_list_overlay(
            self.t().usage_title,
            if is_tr {
                "yerel SQLite telemetrisini yüklemek için `/usage` çalıştırın"
            } else {
                "run `/usage` to load local SQLite telemetry"
            },
            rows,
            area,
            buffer,
        );
    }

    pub fn render_mode_picker(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let height = u16::try_from(MODE_CHOICES.len() + 4).unwrap_or(10);
        let rect = self.overlay(area, height, buffer);
        let lines = MODE_CHOICES
            .iter()
            .enumerate()
            .map(|(index, mode)| {
                let selected = index == self.selection;
                Line::from(vec![
                    Span::styled(
                        format!(
                            " {} ",
                            if *mode == self.permission_mode {
                                "●"
                            } else {
                                "○"
                            }
                        ),
                        Style::default().fg(if *mode == self.permission_mode {
                            SUCCESS
                        } else {
                            BORDER
                        }),
                    ),
                    Span::styled(
                        format!("{mode:<11}"),
                        Style::default()
                            .fg(if selected { ACCENT } else { TEXT })
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                    Span::styled(mode_description(mode, is_tr), Style::default().fg(MUTED)),
                ])
            })
            .collect::<Vec<_>>();
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(if is_tr {
                        " Oturum modu · Enter seç · Esc kapat "
                    } else {
                        " Session mode · Enter select · Esc close "
                    })
                    .border_style(Style::default().fg(ACCENT)),
            )
            .render(rect, buffer);
    }

    pub fn render_repo_picker(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let height = u16::try_from(self.discovered_repos.len() + 4)
            .unwrap_or(12)
            .clamp(8, 22);
        let rect = self.overlay(area, height, buffer);
        let visible = usize::from(rect.height.saturating_sub(2));
        let offset = window_offset(self.discovered_repos.len(), self.selection, visible);
        let lines = if self.discovered_repos.is_empty() {
            vec![Line::from(Span::styled(
                if is_tr {
                    "depo bulunamadı · taramak için /repos çalıştırın"
                } else {
                    "no repositories discovered · run /repos to scan"
                },
                Style::default().fg(MUTED),
            ))]
        } else {
            self.discovered_repos
                .iter()
                .enumerate()
                .skip(offset)
                .take(visible)
                .map(|(index, repo)| {
                    let selected = index == self.selection;
                    let active =
                        repo.active || self.selected_repo.as_deref() == Some(repo.path.as_str());
                    Line::from(vec![
                        Span::styled(
                            format!(" {} ", if active { "●" } else { "○" }),
                            Style::default().fg(if active { SUCCESS } else { BORDER }),
                        ),
                        Span::styled(
                            truncate(
                                &super::render::clean_remote_path(&repo.path),
                                usize::from(rect.width).saturating_sub(18),
                            ),
                            Style::default()
                                .fg(if selected { ACCENT } else { TEXT })
                                .add_modifier(if selected {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                        Span::styled(
                            format!("  {}", truncate(&repo.branch, 14)),
                            Style::default().fg(PURPLE),
                        ),
                    ])
                })
                .collect::<Vec<_>>()
        };
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(
                        " {} · {} ",
                        self.t().repos_title,
                        if is_tr {
                            "Enter geç · Esc kapat"
                        } else {
                            "Enter switch · Esc close"
                        }
                    ))
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false })
            .render(rect, buffer);
    }

    pub fn render_env_picker(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let height = u16::try_from(self.environments.len() + 4)
            .unwrap_or(12)
            .clamp(8, 22);
        let rect = self.overlay(area, height, buffer);
        let visible = usize::from(rect.height.saturating_sub(2));
        let offset = window_offset(self.environments.len(), self.selection, visible);
        let lines = if self.environments.is_empty() {
            vec![Line::from(Span::styled(
                if is_tr {
                    "ortam bulunamadı · yerel ortam etkin"
                } else {
                    "no environments discovered · Local is active"
                },
                Style::default().fg(MUTED),
            ))]
        } else {
            self.environments
                .iter()
                .enumerate()
                .skip(offset)
                .take(visible)
                .map(|(index, env)| {
                    let selected = index == self.selection;
                    let active = env.active || env.name == self.active_environment;
                    Line::from(vec![
                        Span::styled(
                            format!(" {} ", if active { "●" } else { "○" }),
                            Style::default().fg(if active { SUCCESS } else { BORDER }),
                        ),
                        Span::styled(
                            format!("{:<18}", truncate(&env.name, 18)),
                            Style::default()
                                .fg(if selected { ACCENT } else { TEXT })
                                .add_modifier(if selected {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                        Span::styled(env.detail.clone(), Style::default().fg(MUTED)),
                    ])
                })
                .collect::<Vec<_>>()
        };
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(
                        " {} · {} ",
                        self.t().env_title,
                        if is_tr {
                            "Enter geç · Esc kapat"
                        } else {
                            "Enter switch · Esc close"
                        }
                    ))
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false })
            .render(rect, buffer);
    }

    pub fn render_theme_picker(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let height = u16::try_from(THEME_CHOICES.len() + 4).unwrap_or(14);
        let rect = self.overlay(area, height, buffer);
        let lines = THEME_CHOICES
            .iter()
            .enumerate()
            .map(|(index, (name, label))| {
                let selected = index == self.selection;
                let palette = ThemePalette::for_name(name);
                Line::from(vec![
                    Span::styled(
                        format!(
                            " {} ",
                            if *name == self.theme.theme_name {
                                "●"
                            } else {
                                "○"
                            }
                        ),
                        Style::default().fg(if *name == self.theme.theme_name {
                            SUCCESS
                        } else {
                            BORDER
                        }),
                    ),
                    Span::styled(
                        format!("{label:<18}"),
                        Style::default()
                            .fg(if selected { ACCENT } else { TEXT })
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                    Span::styled("██", Style::default().fg(palette.canvas).bg(palette.canvas)),
                    Span::styled("██", Style::default().fg(palette.panel).bg(palette.panel)),
                    Span::styled("██", Style::default().fg(palette.accent).bg(palette.accent)),
                    Span::styled("██", Style::default().fg(palette.text).bg(palette.text)),
                    Span::styled(format!("  {name}"), Style::default().fg(MUTED)),
                ])
            })
            .collect::<Vec<_>>();
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(if is_tr {
                        " Tema · Enter uygula · Esc kapat "
                    } else {
                        " Theme · Enter apply · Esc close "
                    })
                    .border_style(Style::default().fg(ACCENT)),
            )
            .render(rect, buffer);
    }

    pub fn render_artifacts(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let height = u16::try_from(self.artifacts.len() + 4)
            .unwrap_or(12)
            .clamp(8, 24);
        let rect = self.overlay(area, height, buffer);
        let visible = usize::from(rect.height.saturating_sub(2));
        let offset = window_offset(self.artifacts.len(), self.selection, visible);
        let lines = if self.artifacts.is_empty() {
            vec![Line::from(Span::styled(
                if is_tr {
                    "henüz çıktı yok · asistan yanıtındaki kod blokları burada görünür"
                } else {
                    "no artifacts yet · fenced design blocks from answers appear here"
                },
                Style::default().fg(MUTED),
            ))]
        } else {
            self.artifacts
                .iter()
                .enumerate()
                .skip(offset)
                .take(visible)
                .map(|(index, artifact)| {
                    let selected = index == self.selection;
                    Line::from(vec![
                        Span::styled(
                            format!(" {} ", if selected { "▸" } else { " " }),
                            Style::default().fg(ACCENT),
                        ),
                        Span::styled(
                            format!("{:<10}", truncate(&artifact.kind, 10)),
                            Style::default().fg(PURPLE),
                        ),
                        Span::styled(
                            truncate(&artifact.title, usize::from(rect.width).saturating_sub(20)),
                            Style::default()
                                .fg(if selected { ACCENT } else { TEXT })
                                .add_modifier(if selected {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                    ])
                })
                .collect::<Vec<_>>()
        };
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(
                        " {} · {} ",
                        self.t().artifacts_title,
                        if is_tr {
                            "e dışa aktar · Esc kapat"
                        } else {
                            "e export · Esc close"
                        }
                    ))
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false })
            .render(rect, buffer);
    }

    pub fn render_importer(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let rows = self
            .artifacts
            .iter()
            .filter(|row| row.kind != "bug-report")
            .collect::<Vec<_>>();
        let height = u16::try_from(rows.len() + 6).unwrap_or(14).clamp(10, 24);
        let rect = self.overlay(area, height, buffer);
        let visible = usize::from(rect.height.saturating_sub(2));
        let offset = window_offset(rows.len(), self.selection, visible);
        let mut lines = if rows.is_empty() {
            vec![Line::from(Span::styled(
                if is_tr {
                    "kaynak taranmadı · /import Claude Code, Codex CLI ve OpenCode yapılandırmalarını tarar"
                } else {
                    "no sources scanned · /import scans Claude Code, Codex CLI, and OpenCode configs"
                },
                Style::default().fg(MUTED),
            ))]
        } else {
            rows.iter()
                .enumerate()
                .skip(offset)
                .take(visible.saturating_sub(2))
                .map(|(index, row)| {
                    let selected = index == self.selection;
                    let checked = row.kind != "skip" && row.kind != "preview";
                    Line::from(vec![
                        Span::styled(
                            format!(" [{}] ", if checked { "x" } else { " " }),
                            Style::default().fg(if checked { SUCCESS } else { BORDER }),
                        ),
                        Span::styled(
                            format!("{:<12}", truncate(&row.kind, 12)),
                            Style::default().fg(PURPLE),
                        ),
                        Span::styled(
                            truncate(&row.title, usize::from(rect.width).saturating_sub(24)),
                            Style::default()
                                .fg(if selected { ACCENT } else { TEXT })
                                .add_modifier(if selected {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                    ])
                })
                .collect::<Vec<_>>()
        };
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            if is_tr {
                " sırlar ${IMPORT_SECRET_N} olarak maskelenir · Space seç · Enter onayla · Esc kapat"
            } else {
                " secrets are masked as ${IMPORT_SECRET_N} · Space toggle · Enter confirm · Esc close"
            },
            Style::default().fg(BORDER),
        )));
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(
                        " {} · {} ",
                        self.t().import_title,
                        if is_tr {
                            "onayla ve uygula"
                        } else {
                            "confirm apply"
                        }
                    ))
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false })
            .render(rect, buffer);
    }

    pub fn render_updates(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let rect = self.overlay(area, 18, buffer);
        let mut lines = if let Some(info) = &self.update_info {
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(
                        if is_tr { "geçerli " } else { "current " },
                        Style::default().fg(MUTED),
                    ),
                    Span::styled(
                        format!("v{}", info.current.trim_start_matches('v')),
                        Style::default().fg(TEXT),
                    ),
                    Span::styled(
                        if is_tr { "   en son " } else { "   latest " },
                        Style::default().fg(MUTED),
                    ),
                    Span::styled(
                        if info.latest.is_empty() {
                            "?".to_string()
                        } else {
                            format!("v{}", info.latest.trim_start_matches('v'))
                        },
                        Style::default().fg(if info.available { WARNING } else { SUCCESS }),
                    ),
                ]),
                Line::from(Span::styled(
                    if info.available {
                        if is_tr {
                            "güncelleme mevcut · Enter indir ve doğrula"
                        } else {
                            "update available · Enter download and verify"
                        }
                    } else if is_tr {
                        "güncel · yeni sürüm yok"
                    } else {
                        "up to date · no newer release"
                    },
                    Style::default()
                        .fg(if info.available { WARNING } else { SUCCESS })
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    truncate(&info.url, usize::from(rect.width).saturating_sub(6)),
                    Style::default().fg(ACCENT),
                )),
                Line::from(""),
            ];
            if !info.notes.trim().is_empty() {
                let width = usize::from(rect.width).saturating_sub(6).max(16);
                let available_rows = usize::from(rect.height).saturating_sub(8);
                let notes = crate::app::render::markdown_lines(
                    &info.notes,
                    width,
                    Style::default().fg(TEXT),
                );
                lines.extend(notes.into_iter().take(available_rows.max(2)));
                lines.push(Line::from(""));
            }
            lines.push(Line::from(Span::styled(
                if is_tr {
                    "c yeniden denetle · Enter/a uygula · Esc kapat"
                } else {
                    "c re-check · Enter/a apply · Esc close"
                },
                Style::default().fg(BORDER),
            )));
            lines
        } else {
            vec![
                Line::from(Span::styled(
                    if is_tr {
                        "güncelleme durumu yüklenmedi"
                    } else {
                        "update status not loaded"
                    },
                    Style::default().fg(MUTED),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    if is_tr {
                        "c veya /update ile /api/v1/update/status denetleyin"
                    } else {
                        "press c or run /update to check /api/v1/update/status"
                    },
                    Style::default().fg(BORDER),
                )),
            ]
        };
        lines.truncate(usize::from(rect.height).saturating_sub(2).max(1));
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(
                        " {} · {} ",
                        self.t().update_title,
                        if is_tr { "Esc kapat" } else { "Esc close" }
                    ))
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false })
            .render(rect, buffer);
    }

    pub fn render_setup(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let rect = self.overlay(area, 16, buffer);
        let ready_providers = self
            .providers
            .iter()
            .filter(|provider| provider.ready)
            .count();
        let steps = [
            (
                self.session_status != "connecting",
                if is_tr {
                    "daemon bağlantısı"
                } else {
                    "daemon connection"
                },
            ),
            (
                ready_providers > 0,
                if is_tr {
                    "sağlayıcı anahtarı"
                } else {
                    "provider credentials"
                },
            ),
            (
                self.workspace_confirmed,
                if is_tr {
                    "çalışma alanı onayı"
                } else {
                    "workspace confirmation"
                },
            ),
            (
                !self.theme.theme_name.trim().is_empty(),
                if is_tr {
                    "tema seçimi"
                } else {
                    "theme selection"
                },
            ),
            (
                !self.mcp.is_empty() || !fcode_mcp::Preset::all().is_empty(),
                if is_tr {
                    "dahili MCP paketi"
                } else {
                    "bundled MCP pack"
                },
            ),
            (
                self.update_info.is_some(),
                if is_tr {
                    "güncelleme denetimi"
                } else {
                    "update check"
                },
            ),
        ];
        let mut lines = steps
            .iter()
            .enumerate()
            .map(|(index, (ok, label))| {
                let selected = index == self.selection;
                Line::from(vec![
                    Span::styled(
                        format!(" {} ", if *ok { "✓" } else { "○" }),
                        Style::default().fg(if *ok { SUCCESS } else { WARNING }),
                    ),
                    Span::styled(
                        format!("{label:<26}"),
                        Style::default()
                            .fg(if selected { ACCENT } else { TEXT })
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                    Span::styled(
                        if *ok {
                            if is_tr { "hazır" } else { "ready" }
                        } else if is_tr {
                            "gerekli"
                        } else {
                            "needed"
                        },
                        Style::default().fg(if *ok { SUCCESS } else { MUTED }),
                    ),
                ])
            })
            .collect::<Vec<_>>();
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            if is_tr {
                "↑↓ gez · Enter ilerle · Esc kapat · /doctor tam tanılama"
            } else {
                "↑↓ browse · Enter advance · Esc close · /doctor for full diagnostics"
            },
            Style::default().fg(BORDER),
        )));
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(if is_tr {
                        " Kurulum · ilk çalıştırma akışı "
                    } else {
                        " Setup · first-run onboarding "
                    })
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false })
            .render(rect, buffer);
    }

    pub fn render_telemetry(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let rect = self.overlay(area, 15, buffer);
        let bug_url = self
            .artifacts
            .iter()
            .rev()
            .find(|row| row.kind == "bug-report")
            .map(|row| row.detail.clone())
            .or_else(|| {
                self.status
                    .find("https://github.com/")
                    .map(|index| self.status[index..].to_string())
            });
        let mut lines = vec![
            Line::from(Span::styled(
                if is_tr {
                    "yerel öncelikli · telemetri isteğe bağlı"
                } else {
                    "local-first · telemetry is opt-in"
                },
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                if is_tr {
                    "tanılama, ağ dışına yalnızca açıkça etkinleştirildiğinde çıkar"
                } else {
                    "diagnostics never leave the machine unless explicitly enabled"
                },
                Style::default().fg(MUTED),
            )),
            Line::from(""),
        ];
        if self.usage_rows.is_empty() {
            lines.push(Line::from(Span::styled(
                if is_tr {
                    "durum yüklenmedi · /telemetry veya /usage çalıştırın"
                } else {
                    "status not loaded · run /telemetry or /usage"
                },
                Style::default().fg(BORDER),
            )));
        } else {
            lines.extend(
                self.usage_rows
                    .iter()
                    .take(6)
                    .map(|row| Line::from(Span::styled(row.clone(), Style::default().fg(TEXT)))),
            );
        }
        lines.push(Line::from(""));
        if let Some(url) = bug_url {
            lines.push(Line::from(Span::styled(
                if is_tr {
                    "maskelenmiş GitHub taslağı"
                } else {
                    "sanitized GitHub draft"
                },
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(Span::styled(
                truncate(&url, usize::from(rect.width).saturating_sub(6)),
                Style::default().fg(SUCCESS),
            )));
        } else {
            lines.push(Line::from(Span::styled(
                if is_tr {
                    "hata raporu taslağı için /bug-report <açıklama>"
                } else {
                    "run /bug-report <notes> to build a sanitized GitHub draft"
                },
                Style::default().fg(BORDER),
            )));
        }
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(
                        " {} · {} ",
                        self.t().telemetry_title,
                        if is_tr { "Esc kapat" } else { "Esc close" }
                    ))
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false })
            .render(rect, buffer);
    }

    /// `/session` identity card: id, environment, clean workspace, provider,
    /// token breakdown, the exact resume command, and the `/copy` hint.
    pub fn render_session_info(&self, area: Rect, buffer: &mut Buffer) {
        let is_tr = matches!(self.locale, crate::i18n::Locale::Tr);
        let rect = self.overlay(area, 17, buffer);
        let inner = usize::from(rect.width).saturating_sub(6);
        let id = self
            .session
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or("(draft · no session yet)");
        let provider = self
            .model
            .split_once('/')
            .map_or("none", |(provider, _)| provider);
        let branch = if self.branch.trim().is_empty() {
            "-"
        } else {
            self.branch.as_str()
        };
        let value = |text: String, color: Color| Span::styled(text, Style::default().fg(color));
        let rows = [
            ("ID", id.to_string(), ACCENT),
            ("Environment", self.environment_badge(), SUCCESS),
            (
                "Workspace",
                crate::app::render::clean_remote_path(&self.workspace),
                TEXT,
            ),
            ("Branch", branch.to_string(), PURPLE),
            ("Provider", provider.to_string(), TEXT),
            ("Model", self.model.clone(), TEXT),
            (
                "Tokens",
                format!(
                    "{} in · {} out · {} total",
                    self.tokens_in,
                    self.tokens_out,
                    self.tokens_in.saturating_add(self.tokens_out)
                ),
                WARNING,
            ),
        ];
        let mut lines = Vec::new();
        for (name, text, color) in rows {
            lines.push(Line::from(vec![
                Span::styled(format!("  {name:<11}"), Style::default().fg(MUTED)),
                value(truncate(&text, inner.saturating_sub(12)), color),
            ]));
        }
        lines.push(Line::from(""));
        if self
            .session
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty())
        {
            lines.push(Line::from(vec![
                Span::styled("  Resume     ", Style::default().fg(MUTED)),
                value(
                    truncate(&format!("fcode --resume {id}"), inner.saturating_sub(12)),
                    ACCENT,
                ),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::styled("  Resume     ", Style::default().fg(MUTED)),
                value("send a prompt to create a session".to_string(), BORDER),
            ]));
        }
        lines.push(Line::from(vec![
            Span::styled("  Copy       ", Style::default().fg(MUTED)),
            value(
                if is_tr {
                    "/copy son asistan yanıtını panoya kopyalar"
                } else {
                    "/copy copies the latest assistant reply (or transcript)"
                }
                .to_string(),
                TEXT,
            ),
        ]));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            if is_tr {
                " Esc kapat · /copy panoya kopyala "
            } else {
                " Esc close · /copy copies the transcript "
            },
            Style::default().fg(BORDER),
        )));
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(
                        " {} · {} ",
                        if is_tr { "Oturum" } else { "Session" },
                        if is_tr { "Esc kapat" } else { "Esc close" }
                    ))
                    .border_style(Style::default().fg(ACCENT)),
            )
            .wrap(Wrap { trim: false })
            .render(rect, buffer);
    }
}
