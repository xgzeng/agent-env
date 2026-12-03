//! `ratatui` UI rendering for header, inline Agents strip, single-pane list/preview views, and overlays.

use ratatui::Frame;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Wrap};

use crate::engine::SkillStatus;
use crate::git::GitAwareness;
use crate::tui::app::{AppState, Focus, ListItem, ModalState, ViewMode};

/// Draws the complete TUI frame onto `frame`.
pub fn draw(frame: &mut Frame<'_>, app: &AppState) {
    let area = frame.area();
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(8),
            Constraint::Length(2),
        ])
        .split(area);

    render_header_and_agents(frame, app, outer[0]);

    match app.view_mode {
        ViewMode::List => render_list_view(frame, app, outer[1]),
        ViewMode::Preview => render_preview_view(frame, app, outer[1]),
    }

    render_footer(frame, app, outer[2]);

    match &app.modal {
        ModalState::None => {}
        ModalState::Confirm {
            blockers, revised, ..
        } => {
            render_confirm_modal(frame, blockers, *revised);
        }
        ModalState::HardError { title, blockers } => {
            render_hard_error_modal(frame, title, blockers);
        }
        ModalState::Help => {
            render_help_modal(frame);
        }
    }
}

/// Renders one frame into an in-memory `TestBackend` buffer for unit and cold-start tests.
pub fn render_to_test_buffer(app: &AppState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| draw(frame, app))
        .expect("draw test frame");
    terminal.backend().buffer().clone()
}

fn render_header_and_agents(frame: &mut Frame<'_>, app: &AppState, area: Rect) {
    let proj_name = app
        .project_root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project");
    let git_badge = match &app.state.git_awareness {
        GitAwareness::NotARepo => ("git: none", Color::DarkGray),
        GitAwareness::NoManagedSkills => ("git: empty", Color::DarkGray),
        GitAwareness::Ignored => ("git: ignored", Color::Green),
        GitAwareness::Tracked => ("git: tracked", Color::Yellow),
        GitAwareness::UntrackedOrMixed { .. } => ("git: untracked ⚠", Color::Red),
    };
    let enabled_count = app
        .state
        .skills
        .values()
        .filter(|s| s.status.is_effectively_enabled())
        .count();
    let drifted_count = app
        .state
        .skills
        .values()
        .filter(|s| s.status.is_drifted_or_repair())
        .count();
    let global_count = app.state.skills.values().filter(|s| s.is_global).count();

    let header_line = Line::from(vec![
        Span::styled(
            format!(" {proj_name} "),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("({})  ", app.project_root.display()),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(
            format!("[{}]  ", git_badge.0),
            Style::default().fg(git_badge.1),
        ),
        Span::raw(format!(
            "{enabled_count} enabled · {drifted_count} drifted · {global_count} global"
        )),
    ]);

    let mut agent_spans = vec![Span::styled(
        " Agents: [.agents/skills canonical] ",
        Style::default().fg(Color::Cyan),
    )];
    for (idx, agent) in app.state.agents.iter().enumerate() {
        let mark = if agent.project_disabled { "[ ]" } else { "[x]" };
        let focused = app.focus == Focus::AgentsStrip && idx == app.agent_cursor;
        let shared = if agent.project_disabled && agent.dir_actively_linked {
            "*"
        } else {
            ""
        };
        let style = if focused {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD)
        } else if agent.project_disabled {
            Style::default().fg(Color::DarkGray)
        } else {
            Style::default().fg(Color::Green)
        };
        agent_spans.push(Span::styled(
            format!(
                " {mark} {} ({}){shared} ",
                agent.info.display_name, agent.target_dir
            ),
            style,
        ));
        agent_spans.push(Span::raw(" "));
    }

    let border_style = if app.focus == Focus::AgentsStrip {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default().fg(Color::DarkGray)
    };

    let widget = Paragraph::new(vec![header_line, Line::from(agent_spans)])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" skills-companion ")
                .border_style(border_style),
        )
        .wrap(Wrap { trim: false });
    frame.render_widget(widget, area);
}

fn render_list_view(frame: &mut Frame<'_>, app: &AppState, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(3)])
        .split(area);

    let search_prefix = if app.search_mode { "/ " } else { "Filter: " };
    let search_text = format!(
        "{search_prefix}{}  [Tab: {}]  [f: {}]",
        if app.search_query.is_empty() && !app.search_mode {
            "<press / to search>"
        } else {
            &app.search_query
        },
        app.status_filter.label(),
        app.facet_filter.label()
    );
    let search_bar = Paragraph::new(search_text).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Search & Filters "),
    );
    frame.render_widget(search_bar, chunks[0]);

    let mut max_name_width: usize = "Name".len();
    let rows: Vec<Row<'_>> = app
        .filtered_items
        .iter()
        .map(|item| match item {
            ListItem::Preset { name, missing } => {
                max_name_width = max_name_width.max(name.chars().count());
                let enabled = app.manifest.presets.enabled.contains(name);
                let members = app.state.preset_members.get(name);
                let total = members.map(|m| m.len()).unwrap_or(0);
                let active = members
                    .map(|m| {
                        m.iter()
                            .filter(|s| app.state.effective_enabled.contains(*s))
                            .count()
                    })
                    .unwrap_or(0);
                let (enabled_char, enabled_color) =
                    if (total > 0 && active == total) || (total == 0 && enabled) {
                        ("●", Color::Green)
                    } else if active > 0 {
                        ("◐", Color::Yellow)
                    } else {
                        ("○", Color::DarkGray)
                    };
                let name_style = if *missing {
                    Style::default().fg(Color::Red)
                } else {
                    Style::default().fg(Color::Magenta)
                };
                let (status_text, status_style) = if *missing {
                    ("Missing", Style::default().fg(Color::Red))
                } else {
                    ("", Style::default())
                };
                let desc = app
                    .catalog
                    .find_preset(name)
                    .and_then(|p| p.description.as_deref())
                    .unwrap_or("")
                    .replace('\n', " ");
                Row::new(vec![
                    Cell::from(name.as_str()).style(name_style),
                    Cell::from(enabled_char).style(Style::default().fg(enabled_color)),
                    Cell::from(status_text).style(status_style),
                    Cell::from("—").style(Style::default().fg(Color::DarkGray)),
                    Cell::from(desc).style(Style::default().fg(Color::DarkGray)),
                ])
            }
            ListItem::VirtualGroup { name } => {
                max_name_width = max_name_width.max(name.chars().count());
                Row::new(vec![
                    Cell::from(name.as_str()).style(Style::default().fg(Color::Cyan)),
                    Cell::from(""),
                    Cell::from(""),
                    Cell::from(""),
                    Cell::from("Skills not covered by any preset")
                        .style(Style::default().fg(Color::DarkGray)),
                ])
            }
            ListItem::Skill { name, .. } => {
                let skill = &app.state.skills[name];
                let (enabled_char, enabled_color) = if skill.status.is_effectively_enabled() {
                    ("●", Color::Green)
                } else {
                    ("○", Color::DarkGray)
                };
                let (status_text, status_color) = match skill.status {
                    SkillStatus::EnabledInSync => ("In Sync", Color::Green),
                    SkillStatus::EnabledNeedRepair(_) => ("NeedRepair", Color::Yellow),
                    SkillStatus::EnabledOutdated => ("Outdated", Color::Yellow),
                    SkillStatus::EnabledModified => ("Modified", Color::Yellow),
                    SkillStatus::ConflictUnmanaged => ("Conflict", Color::Red),
                    SkillStatus::MissingFromLibrary => ("Missing", Color::Red),
                    SkillStatus::Stale { .. } => ("Stale", Color::Red),
                    SkillStatus::DisabledOverride => ("Override", Color::DarkGray),
                    SkillStatus::Unmanaged => ("Unmanaged", Color::Gray),
                    SkillStatus::GlobalOnly | SkillStatus::LibraryOnly => ("", Color::DarkGray),
                };
                let (global_text, global_style) = if skill.is_global {
                    ("Global", Style::default().fg(Color::Cyan))
                } else {
                    ("—", Style::default().fg(Color::DarkGray))
                };
                let desc = skill
                    .catalog_entry
                    .as_ref()
                    .and_then(|i| i.description.as_deref())
                    .unwrap_or("")
                    .replace('\n', " ");
                let display_name = format!("  |- {name}");
                max_name_width = max_name_width.max(display_name.chars().count());
                Row::new(vec![
                    Cell::from(display_name),
                    Cell::from(enabled_char).style(Style::default().fg(enabled_color)),
                    Cell::from(status_text).style(Style::default().fg(status_color)),
                    Cell::from(global_text).style(global_style),
                    Cell::from(desc).style(Style::default().fg(Color::DarkGray)),
                ])
            }
        })
        .collect();

    let header = Row::new(["Name", "On", "Status", "Global", "Description"]).style(
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );

    let name_col_width = u16::try_from(max_name_width.clamp(4, 48)).unwrap_or(48);
    let widths = [
        Constraint::Length(name_col_width),
        Constraint::Length(2),
        Constraint::Length(11),
        Constraint::Length(6),
        Constraint::Fill(1),
    ];

    let list_border = if app.focus == Focus::List {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let table_widget = Table::new(rows, widths)
        .header(header)
        .column_spacing(1)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Presets & Skills ")
                .border_style(list_border),
        )
        .row_highlight_style(
            Style::default()
                .bg(Color::Blue)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        );

    let mut table_state = TableState::default();
    if app.selected_item().is_some() {
        table_state.select(Some(app.selected_idx));
    }
    frame.render_stateful_widget(table_widget, chunks[1], &mut table_state);
}

fn render_preview_view(frame: &mut Frame<'_>, app: &AppState, area: Rect) {
    let mut lines: Vec<Line<'_>> = Vec::new();

    if app.focus == Focus::AgentsStrip
        && let Some(agent) = app.state.agents.get(app.agent_cursor)
    {
        lines.push(Line::from(Span::styled(
            format!("Agent: {} ({})", agent.info.display_name, agent.info.key),
            Style::default().add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(format!("Target dir: {}", agent.target_dir)));
        lines.push(Line::from(format!(
            "Project state: {}",
            if agent.project_disabled {
                "disabled"
            } else {
                "active"
            }
        )));
        if !agent.shared_active_peers.is_empty() {
            lines.push(Line::from(format!(
                "Shared directory active via: {}",
                agent.shared_active_peers.join(", ")
            )));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(
            "Note: Canonical .agents/skills/ is always deployed; toggling here controls relative symlinks only.",
        ));
    } else if let Some(item) = app.selected_item() {
        match item {
            ListItem::Preset { name, missing } => {
                lines.push(Line::from(Span::styled(
                    format!("Preset: {name}"),
                    Style::default().add_modifier(Modifier::BOLD),
                )));
                if *missing {
                    lines.push(Line::from(Span::styled(
                        "Status: Missing Preset (absent from local Skills Manager catalog)",
                        Style::default().fg(Color::Red),
                    )));
                } else if let Some(preset) = app.catalog.find_preset(name) {
                    if let Some(desc) = &preset.description {
                        lines.push(Line::from(format!("Description: {desc}")));
                    }
                    lines.push(Line::from(format!(
                        "Enabled in project: {}",
                        app.manifest.presets.enabled.contains(name)
                    )));
                    lines.push(Line::from(""));
                    lines.push(Line::from("Member skills:"));
                    if let Some(members) = app.state.preset_members.get(name) {
                        for m in members {
                            let st = app
                                .state
                                .skills
                                .get(m)
                                .map(|s| s.status.label())
                                .unwrap_or("Unknown");
                            lines.push(Line::from(format!("  - {m}: {st}")));
                        }
                    }
                }
            }
            ListItem::VirtualGroup { .. } => {}
            ListItem::Skill { name, .. } => {
                let skill = &app.state.skills[name];
                lines.push(Line::from(Span::styled(
                    format!("Skill: {name}"),
                    Style::default().add_modifier(Modifier::BOLD),
                )));
                lines.push(Line::from(format!("Status: {}", skill.status.label())));
                if let Some(cat) = &skill.catalog_entry {
                    if let Some(src_type) = &cat.source_type {
                        lines.push(Line::from(format!("Source: {src_type}")));
                    }
                    lines.push(Line::from(format!("Central path: {}", cat.path.display())));
                    if !cat.presets.is_empty() {
                        lines.push(Line::from(format!("Presets: {}", cat.presets.join(", "))));
                    }
                    if !cat.tags.is_empty() {
                        lines.push(Line::from(format!("Tags: {}", cat.tags.join(", "))));
                    }
                    if !cat.deployed_to.is_empty() {
                        lines.push(Line::from(format!(
                            "Global deployments: {}",
                            cat.deployed_to.join(", ")
                        )));
                    }
                }
                lines.push(Line::from(format!(
                    "Project path: {}",
                    app.project_root.join(".agents/skills").join(name).display()
                )));
                if !skill.desired_links.is_empty() {
                    lines.push(Line::from(format!(
                        "Active links: {}",
                        skill
                            .desired_links
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    )));
                }
                if let Some((cached_name, doc)) = &app.cached_skill_doc
                    && cached_name == name
                    && doc.exists
                {
                    if !doc.frontmatter.is_empty() {
                        lines.push(Line::from(""));
                        lines.push(Line::from("SKILL.md frontmatter:"));
                        for (k, v) in &doc.frontmatter {
                            lines.push(Line::from(format!("  {k}: {v}")));
                        }
                    }
                    lines.push(Line::from(""));
                    for body_line in doc.body.lines() {
                        lines.push(Line::from(body_line.to_string()));
                    }
                }
            }
        }
    } else {
        lines.push(Line::from("No items match the current search/filters."));
    }

    let preview = Paragraph::new(lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Preview (Esc: back) ")
                .border_style(Style::default().fg(Color::Cyan)),
        )
        .scroll((app.preview_scroll, 0))
        .wrap(Wrap { trim: false });
    frame.render_widget(preview, area);
}

fn render_footer(frame: &mut Frame<'_>, app: &AppState, area: Rect) {
    let hints = if app.view_mode == ViewMode::Preview {
        "j/k: scroll · J/K: page · g: top · Space: toggle · u: update · Esc: back · ?: help · q: quit"
    } else if app.focus == Focus::AgentsStrip {
        "h/l: select agent · Space: toggle · Enter: preview · R: reset all · a: list · ?: help · q: quit"
    } else {
        "j/k: move · Enter: preview · Space: toggle · u: update · S: sync · i: .gitignore · /: search · Tab: status · f: facet · a: agents · ?: help · q: quit"
    };
    let toast = app.toast.as_deref().unwrap_or("");
    let widget = Paragraph::new(vec![
        Line::from(Span::styled(hints, Style::default().fg(Color::DarkGray))),
        Line::from(Span::styled(toast, Style::default().fg(Color::Yellow))),
    ]);
    frame.render_widget(widget, area);
}

fn render_confirm_modal(
    frame: &mut Frame<'_>,
    blockers: &[crate::error::ConfirmableBlocker],
    revised: bool,
) {
    let area = centered_rect(76, 60, frame.area());
    frame.render_widget(Clear, area);
    let mut lines = Vec::new();
    if revised {
        lines.push(Line::from(Span::styled(
            "WARNING: Disk state changed during confirmation — revised blocker list:",
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));
    }
    for b in blockers {
        lines.push(Line::from(format!("• {b}")));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "[y / Enter] Confirm & apply    [n / Esc] Cancel (zero writes)",
        Style::default().fg(Color::Yellow),
    )));
    let modal = Paragraph::new(lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Confirm Destructive/Overwriting Action ")
                .border_style(Style::default().fg(Color::Yellow)),
        )
        .wrap(Wrap { trim: false });
    frame.render_widget(modal, area);
}

fn render_hard_error_modal(
    frame: &mut Frame<'_>,
    title: &str,
    blockers: &[crate::error::HardBlocker],
) {
    let area = centered_rect(76, 55, frame.area());
    frame.render_widget(Clear, area);
    let mut lines = Vec::new();
    for b in blockers {
        lines.push(Line::from(format!("• {b}")));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(
        "[Enter / Esc] Dismiss (hard blocker — cannot be bypassed)",
    ));
    let modal = Paragraph::new(lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" {title} "))
                .border_style(Style::default().fg(Color::Red)),
        )
        .wrap(Wrap { trim: false });
    frame.render_widget(modal, area);
}

fn render_help_modal(frame: &mut Frame<'_>) {
    let area = centered_rect(70, 65, frame.area());
    frame.render_widget(Clear, area);
    let help_lines = vec![
        Line::from("Navigation: j/k or ↑/↓ · g/G top/bottom · Enter open preview · Esc back"),
        Line::from(
            "Preview: j/k or ↑/↓ scroll · J/K or PgUp/PgDn page · g top · Esc return to list",
        ),
        Line::from(
            "Agents strip: a toggle focus · h/l select agent · Space toggle · Enter preview · R reset",
        ),
        Line::from(
            "Search & Filter: / fuzzy search · Esc clear · Tab status filter · f preset/tag",
        ),
        Line::from(
            "Actions: Space toggle · u update skill · S sync · i update .gitignore · r refresh",
        ),
        Line::from("General: ? close help · q or Ctrl+C quit"),
    ];
    let modal = Paragraph::new(help_lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Keybindings ")
                .border_style(Style::default().fg(Color::Cyan)),
        )
        .wrap(Wrap { trim: false });
    frame.render_widget(modal, area);
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}
