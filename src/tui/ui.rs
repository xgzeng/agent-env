//! `ratatui` UI rendering for header, inline Agents strip, single-pane list/preview views, and overlays.

use ratatui::Frame;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Wrap};

use crate::engine::{EvaluatedSkill, RepairReason, SkillProvenance, SkillStatus};
use crate::git::GitAwareness;
use crate::tui::app::{
    AfterSave, AppState, Focus, ListItem, ModalState, PendingSkillChange, QuitChoice, ViewMode,
};

/// Draws the complete TUI frame onto `frame`.
pub fn draw(frame: &mut Frame<'_>, app: &AppState) {
    const HEADER_HEIGHT: u16 = 4;
    const MIN_MAIN_HEIGHT: u16 = 8;
    const FOOTER_HEIGHT: u16 = 2;

    let area = frame.area();
    let status = status_paragraph(app);
    let mut status_frame = Block::bordered()
        .title(" Status ")
        .border_style(Style::default().fg(Color::DarkGray));
    let status_inner = status_frame.inner(area);
    let border_height = area.height - status_inner.height;
    let content_height = status.line_count(status_inner.width);
    let max_status_height = area
        .height
        .saturating_sub(HEADER_HEIGHT + MIN_MAIN_HEIGHT + FOOTER_HEIGHT)
        .max(border_height + 1);
    let status_height = (content_height.max(1) + usize::from(border_height))
        .min(usize::from(max_status_height)) as u16;
    if content_height > usize::from(status_height - border_height) {
        status_frame = status_frame.title_bottom(" … ");
    }

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(HEADER_HEIGHT),
            Constraint::Min(MIN_MAIN_HEIGHT),
            Constraint::Length(status_height),
            Constraint::Length(FOOTER_HEIGHT),
        ])
        .split(area);

    render_header_and_agents(frame, app, outer[0]);

    match app.view_mode {
        ViewMode::List => render_list_view(frame, app, outer[1]),
        ViewMode::Preview => render_preview_view(frame, app, outer[1]),
    }

    frame.render_widget(status.block(status_frame), outer[2]);
    render_footer(frame, app, outer[3]);

    match &app.modal {
        ModalState::None => {}
        ModalState::Confirm {
            plan,
            blockers,
            revised,
            after_save,
            ..
        } => {
            render_confirm_modal(
                frame,
                plan,
                blockers,
                *revised,
                *after_save,
                app.preview_scroll,
            );
        }
        ModalState::HardError { title, blockers } => {
            render_hard_error_modal(frame, title, blockers);
        }
        ModalState::Partial {
            summary,
            pending,
            error,
        } => {
            render_partial_modal(frame, summary, pending, error, app.preview_scroll);
        }
        ModalState::Help => {
            render_help_modal(frame);
        }
        ModalState::QuitUnsaved { selected } => render_quit_modal(frame, *selected),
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
        .keys()
        .filter(|name| app.skill_is_drifted(name))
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
    let mcp_selection = app.mcp_selection();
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
            ListItem::McpPreset { id } => {
                let preset = app.mcp_registry.presets.get(id);
                let label = format!(
                    "[MCP preset] {}",
                    preset
                        .and_then(|preset| preset.name.as_deref())
                        .unwrap_or(id)
                );
                max_name_width = max_name_width.max(label.chars().count());
                let enabled = app.manifest.mcp.presets.enabled.contains(id);
                let members = preset
                    .map(|preset| {
                        format!(
                            "{}/{} members",
                            preset
                                .members
                                .intersection(&mcp_selection.enabled_servers)
                                .count(),
                            preset.members.len()
                        )
                    })
                    .unwrap_or_default();
                Row::new(vec![
                    Cell::from(label).style(Style::default().fg(Color::Magenta)),
                    Cell::from(if enabled { "●" } else { "○" }),
                    Cell::from(if preset.is_none() { "Missing" } else { "" }),
                    Cell::from("—"),
                    Cell::from(members),
                ])
            }
            ListItem::McpServer { id, preset } => {
                let server = app.mcp_registry.servers.get(id);
                let label = format!(
                    "{}[MCP server] {}",
                    if preset.is_some() { "  |- " } else { "" },
                    server
                        .and_then(|server| server.name.as_deref())
                        .unwrap_or(id)
                );
                max_name_width = max_name_width.max(label.chars().count());
                let enabled = mcp_selection.enabled_servers.contains(id);
                let status = if server.is_none() {
                    "Missing"
                } else if app.manifest.mcp.servers.disabled.contains(id) {
                    "Override"
                } else if app
                    .mcp_plan
                    .as_ref()
                    .is_some_and(|plan| plan.is_drifted(id))
                {
                    "Pending"
                } else {
                    ""
                };
                Row::new(vec![
                    Cell::from(label),
                    Cell::from(if enabled { "●" } else { "○" }),
                    Cell::from(status),
                    Cell::from("—"),
                    Cell::from(id.as_str()),
                ])
            }
            ListItem::Skill { name, .. } => {
                let skill = &app.state.skills[name];
                let (enabled_char, enabled_color) = if skill.status.is_effectively_enabled() {
                    ("●", Color::Green)
                } else {
                    ("○", Color::DarkGray)
                };
                let (status_text, status_color) = if app.pending_skill_change(name).is_some() {
                    ("Pending", Color::Cyan)
                } else {
                    match skill.status {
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
                    }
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
                                .pending_skill_change(m)
                                .map(PendingSkillChange::label)
                                .or_else(|| app.state.skills.get(m).map(|s| s.status.label()))
                                .unwrap_or("Unknown");
                            lines.push(Line::from(format!("  - {m}: {st}")));
                        }
                    }
                }
            }
            ListItem::VirtualGroup { .. } => {}
            ListItem::McpPreset { id } => {
                lines.push(Line::from(format!("MCP preset: {id}")));
                if let Some(preset) = app.mcp_registry.presets.get(id) {
                    let selected = app.mcp_selection();
                    for member in &preset.members {
                        lines.push(Line::from(format!(
                            "  - {member}: {}",
                            if selected.enabled_servers.contains(member) {
                                "enabled"
                            } else {
                                "disabled"
                            }
                        )));
                    }
                }
            }
            ListItem::McpServer { id, .. } => {
                lines.push(Line::from(format!("MCP server: {id}")));
                for file in app.mcp_plan.iter().flat_map(|plan| &plan.files) {
                    if let Some(status) = file.statuses.get(id) {
                        lines.push(Line::from(format!(
                            "{} for {} at {}",
                            status.label(),
                            file.target.agent_key(),
                            file.target.relative_path()
                        )));
                    }
                    for action in file.actions.iter().filter(|action| &action.server == id) {
                        lines.push(Line::from(format!(
                            "{} for {} at {}",
                            action.kind,
                            file.target.agent_key(),
                            file.target.relative_path()
                        )));
                    }
                }
            }
            ListItem::Skill { name, .. } => {
                let skill = &app.state.skills[name];
                lines.push(Line::from(Span::styled(
                    format!("Skill: {name}"),
                    Style::default().add_modifier(Modifier::BOLD),
                )));
                let change = app.pending_skill_change(name);
                let status = change.map_or_else(|| skill.status.label(), PendingSkillChange::label);
                lines.push(Line::from(format!("Status: {status}")));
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
                        "{}: {}",
                        if change.is_some() {
                            "Links after save"
                        } else {
                            "Active links"
                        },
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

struct SelectedStatusLine {
    subject: String,
    status_label: &'static str,
    status_color: Color,
    detail: String,
}

fn status_paragraph(app: &AppState) -> Paragraph<'static> {
    let info = describe_selected_status(app);
    let mut spans = Vec::new();
    if !info.subject.is_empty() {
        spans.push(Span::styled(
            info.subject,
            Style::default().add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(" · "));
    }
    spans.push(Span::styled(
        info.status_label,
        Style::default()
            .fg(info.status_color)
            .add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::raw(format!(" — {}", info.detail)));

    Paragraph::new(Line::from(spans)).wrap(Wrap { trim: true })
}

fn describe_selected_status(app: &AppState) -> SelectedStatusLine {
    if app.focus == Focus::AgentsStrip {
        if let Some(agent) = app.state.agents.get(app.agent_cursor) {
            let subject = format!("{} ({})", agent.info.display_name, agent.info.key);
            if agent.target_dir.is_empty() || agent.target_dir == ".agents/skills" {
                return SelectedStatusLine {
                    subject,
                    status_label: if agent.project_disabled { "MCP disabled" } else { "MCP active" },
                    status_color: if agent.project_disabled { Color::DarkGray } else { Color::Green },
                    detail: "Space stages MCP targeting. Canonical skills stay available in .agents/skills/.".into(),
                };
            }
            if !agent.project_disabled {
                let detail = if !agent.shared_active_peers.is_empty() {
                    format!(
                        "symlinks enabled in {} (shared with {}); canonical .agents/skills/ always deployed",
                        agent.target_dir,
                        agent.shared_active_peers.join(", ")
                    )
                } else {
                    format!(
                        "symlinks enabled in {}; canonical .agents/skills/ always deployed",
                        agent.target_dir
                    )
                };
                return SelectedStatusLine {
                    subject,
                    status_label: "Active",
                    status_color: Color::Green,
                    detail,
                };
            }

            let (status_color, detail) = if agent.dir_actively_linked {
                (
                    Color::Yellow,
                    format!(
                        "project symlinks excluded, but {} stays linked via {}",
                        agent.target_dir,
                        agent.shared_active_peers.join(", ")
                    ),
                )
            } else {
                (
                    Color::DarkGray,
                    format!(
                        "symlinks excluded for {} (Space to enable, R to reset all)",
                        agent.target_dir
                    ),
                )
            };
            return SelectedStatusLine {
                subject,
                status_label: "Disabled",
                status_color,
                detail,
            };
        }

        return SelectedStatusLine {
            subject: "Agents".to_string(),
            status_label: "Canonical Only",
            status_color: Color::Cyan,
            detail:
                "no non-canonical Skills Manager agents enabled; .agents/skills/ is used directly"
                    .to_string(),
        };
    }

    let Some(item) = app.selected_item() else {
        return SelectedStatusLine {
            subject: String::new(),
            status_label: "No selection",
            status_color: Color::DarkGray,
            detail: "no items match the current search or filters (Esc to clear)".to_string(),
        };
    };

    match item {
        ListItem::McpPreset { id } | ListItem::McpServer { id, .. } => {
            let preset = matches!(item, ListItem::McpPreset { .. });
            let enabled = if preset {
                app.manifest.mcp.presets.enabled.contains(id)
            } else {
                app.mcp_selection().enabled_servers.contains(id)
            };
            SelectedStatusLine {
                subject: format!("MCP {} {id}", if preset { "preset" } else { "server" }),
                status_label: if enabled { "Selected" } else { "Disabled" },
                status_color: if enabled {
                    Color::Green
                } else {
                    Color::DarkGray
                },
                detail: "Space stages the selection. Save reviews pending MCP actions.".into(),
            }
        }
        ListItem::Preset { name, missing } => {
            let subject = format!("Preset {name}");
            if *missing {
                return SelectedStatusLine {
                    subject,
                    status_label: "Missing Preset",
                    status_color: Color::Red,
                    detail: "enabled in .skills-companion.toml, not found in local Skills Manager (stale cleanup paused)"
                        .to_string(),
                };
            }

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
            let overridden = members
                .map(|m| {
                    m.iter()
                        .filter(|s| {
                            app.state.skills.get(*s).is_some_and(|sk| {
                                matches!(sk.status, SkillStatus::DisabledOverride)
                            })
                        })
                        .count()
                })
                .unwrap_or(0);
            let drifted = members
                .map(|m| m.iter().filter(|s| app.skill_is_drifted(s)).count())
                .unwrap_or(0);
            let pending = members
                .map(|m| {
                    m.iter()
                        .filter(|s| app.pending_skill_change(s).is_some())
                        .count()
                })
                .unwrap_or(0);

            if pending > 0 {
                let mut notes = vec![format!(
                    "{active}/{total} skills enabled in draft, {pending} pending"
                )];
                if overridden > 0 {
                    notes.push(format!("{overridden} overridden off"));
                }
                if drifted > 0 {
                    notes.push(format!("{drifted} drifted/need repair on disk"));
                }
                return SelectedStatusLine {
                    subject,
                    status_label: "Pending",
                    status_color: Color::Cyan,
                    detail: notes.join(" · "),
                };
            }

            if enabled {
                if total == 0 {
                    SelectedStatusLine {
                        subject,
                        status_label: "Enabled",
                        status_color: Color::Green,
                        detail: "0 member skills in Skills Manager".to_string(),
                    }
                } else if active == total {
                    let (status_color, detail) = if drifted > 0 {
                        (
                            Color::Yellow,
                            format!(
                                "{active}/{total} skills active, {drifted} drifted/need repair (S to sync)"
                            ),
                        )
                    } else {
                        (
                            Color::Green,
                            format!("{active}/{total} skills active and in sync"),
                        )
                    };
                    SelectedStatusLine {
                        subject,
                        status_label: "Enabled",
                        status_color,
                        detail,
                    }
                } else {
                    let mut notes = vec![format!("{active}/{total} skills active")];
                    if overridden > 0 {
                        notes.push(format!("{overridden} overridden off"));
                    }
                    if drifted > 0 {
                        notes.push(format!("{drifted} drifted/need repair"));
                    }
                    SelectedStatusLine {
                        subject,
                        status_label: "Partial",
                        status_color: Color::Yellow,
                        detail: notes.join(", "),
                    }
                }
            } else if active > 0 {
                SelectedStatusLine {
                    subject,
                    status_label: "Disabled (Partial)",
                    status_color: Color::Yellow,
                    detail: format!(
                        "{active}/{total} member skills enabled independently (Space to enable preset)"
                    ),
                }
            } else {
                SelectedStatusLine {
                    subject,
                    status_label: "Disabled",
                    status_color: Color::DarkGray,
                    detail: format!("{total} member skill(s) available (Space to enable)"),
                }
            }
        }
        ListItem::VirtualGroup { .. } => SelectedStatusLine {
            subject: String::new(),
            status_label: "No selection",
            status_color: Color::DarkGray,
            detail: "no items match the current search or filters (Esc to clear)".to_string(),
        },
        ListItem::Skill { name, .. } => describe_skill_status(
            &app.state.skills[name],
            app.state.any_missing_preset,
            app.pending_skill_change(name),
        ),
    }
}

fn describe_skill_status(
    skill: &EvaluatedSkill,
    any_missing_preset: bool,
    change: Option<PendingSkillChange>,
) -> SelectedStatusLine {
    let status_color = match skill.status {
        SkillStatus::EnabledInSync => Color::Green,
        SkillStatus::EnabledNeedRepair(_)
        | SkillStatus::EnabledOutdated
        | SkillStatus::EnabledModified => Color::Yellow,
        SkillStatus::ConflictUnmanaged
        | SkillStatus::MissingFromLibrary
        | SkillStatus::Stale { .. } => Color::Red,
        SkillStatus::GlobalOnly => Color::Cyan,
        SkillStatus::Unmanaged => Color::Gray,
        SkillStatus::DisabledOverride | SkillStatus::LibraryOnly => Color::DarkGray,
    };

    let global_agents = skill
        .catalog_entry
        .as_ref()
        .map(|c| c.deployed_to.join(", "))
        .unwrap_or_default();

    let primary = match &skill.status {
        SkillStatus::ConflictUnmanaged => format!(
            "differing unmanaged copy exists at .agents/skills/{} ({})",
            skill.name,
            if change.is_some() {
                "save to review overwrite"
            } else {
                "S to queue sync"
            }
        ),
        SkillStatus::MissingFromLibrary => {
            "requested skill is missing from local Skills Manager".to_string()
        }
        _ if change.is_some() => "Press s to save the draft".to_string(),
        SkillStatus::EnabledInSync => {
            if skill.desired_links.is_empty() {
                "matches central library; canonical .agents/skills/ copy only".to_string()
            } else {
                format!(
                    "matches central library; {} agent symlink(s) healthy",
                    skill.desired_links.len()
                )
            }
        }
        SkillStatus::EnabledNeedRepair(reasons) => {
            format!(
                "{} (S to repair)",
                format_repair_reasons(&skill.name, reasons)
            )
        }
        SkillStatus::EnabledOutdated => {
            let has_link_issues = !skill.missing_links.is_empty()
                || !skill.foreign_links.is_empty()
                || !skill.obsolete_links.is_empty();
            if has_link_issues {
                "central library has a newer version and links need sync (u to update, S to repair links)"
                    .to_string()
            } else {
                "central library has a newer version; local copy unmodified (u to update)"
                    .to_string()
            }
        }
        SkillStatus::EnabledModified => {
            "locally edited in .agents/skills/; protected from overwrite (u to overwrite from library)"
                .to_string()
        }
        SkillStatus::Stale { on_disk } => {
            if any_missing_preset {
                "no longer enabled; cleanup paused due to missing preset".to_string()
            } else if *on_disk {
                "no longer enabled; deployed copy remains on disk (S to clean up)".to_string()
            } else {
                "no longer enabled; orphaned ledger/links remain (S to clean up)".to_string()
            }
        }
        SkillStatus::DisabledOverride => {
            "excluded via [skills] disabled overriding enabled preset (Space to re-enable)"
                .to_string()
        }
        SkillStatus::Unmanaged => format!(
            "project-local skill in .agents/skills/{} not managed by skills-companion (read-only)",
            skill.name
        ),
        SkillStatus::GlobalOnly => format!(
            "deployed globally ({global_agents}), not enabled in this project (Space to enable)"
        ),
        SkillStatus::LibraryOnly => {
            "available in central library, not enabled in this project (Space to enable)".to_string()
        }
    };

    let mut parts = vec![primary];
    match &skill.provenance {
        SkillProvenance::ViaPresets(presets) => {
            parts.push(format!("via preset {}", presets.join(", ")));
        }
        SkillProvenance::Explicit => {
            parts.push("explicitly enabled".to_string());
        }
        SkillProvenance::OverrideOff | SkillProvenance::None => {}
    }
    if skill.embedded_git.is_some() {
        parts.push("embedded .git detected".to_string());
    }
    if skill.is_global && !matches!(skill.status, SkillStatus::GlobalOnly) {
        parts.push(format!("also global ({global_agents})"));
    }

    SelectedStatusLine {
        subject: skill.name.clone(),
        status_label: change.map_or_else(|| skill.status.label(), PendingSkillChange::label),
        status_color: if change.is_some() {
            Color::Cyan
        } else {
            status_color
        },
        detail: parts.join(" · "),
    }
}

fn format_repair_reasons(skill_name: &str, reasons: &[RepairReason]) -> String {
    let mut parts = Vec::new();
    for reason in reasons {
        match reason {
            RepairReason::MissingCanonicalDir => {
                parts.push(format!("missing .agents/skills/{skill_name}"));
            }
            RepairReason::AdoptFreshClone => {
                parts.push("local copy matches library, ready to adopt".to_string());
            }
            RepairReason::LedgerHashRepair => {
                parts.push("ledger hash out of date".to_string());
            }
            RepairReason::LinksOutOfSync {
                missing_links,
                foreign_links,
                obsolete_links,
            } => {
                if !missing_links.is_empty() {
                    parts.push(format_link_list("missing link", missing_links));
                }
                if !foreign_links.is_empty() {
                    parts.push(format_link_list("foreign conflict", foreign_links));
                }
                if !obsolete_links.is_empty() {
                    parts.push(format_link_list("obsolete link", obsolete_links));
                }
            }
        }
    }
    if parts.is_empty() {
        "needs reconciliation".to_string()
    } else {
        parts.join("; ")
    }
}

fn format_link_list(label: &str, links: &[String]) -> String {
    if links.len() <= 2 {
        format!("{label}: {}", links.join(", "))
    } else {
        format!("{} {label}s", links.len())
    }
}

fn render_footer(frame: &mut Frame<'_>, app: &AppState, area: Rect) {
    let hints = if app.view_mode == ViewMode::Preview {
        "j/k: scroll · J/K: page · g: top · Space: toggle · u: queue update · Esc: back · ?: help · q: quit"
    } else if app.focus == Focus::AgentsStrip {
        "h/l: select agent · Space: toggle · Enter: preview · R: reset all · a: list · ?: help · q: quit"
    } else {
        "j/k: move · Enter: preview · Space: toggle · u: queue update · S: queue sync · i: .gitignore · /: search · Tab: status · f: facet · a: agents · ?: help · q: quit"
    };
    let save = if app.has_pending_changes() {
        "Unsaved · s: save · d: discard · "
    } else {
        "s: save · "
    };
    let widget = Paragraph::new(vec![
        Line::from(vec![
            Span::styled(save, Style::default().fg(Color::Cyan)),
            Span::styled(hints, Style::default().fg(Color::DarkGray)),
        ]),
        Line::from(Span::styled(
            app.toast.as_deref().unwrap_or(""),
            Style::default().fg(Color::Yellow),
        )),
    ]);
    frame.render_widget(widget, area);
}

fn render_quit_modal(frame: &mut Frame<'_>, selected: QuitChoice) {
    const DIALOG_WIDTH: u16 = 50;
    const FULL_BUTTON_WIDTH: u16 = 38;

    let screen = frame.area();
    let width = DIALOG_WIDTH.min(screen.width);
    let warning = Style::default().fg(Color::Yellow);
    let full_buttons = width >= FULL_BUTTON_WIDTH;
    let padding = if full_buttons { " " } else { "" };
    let action = |choice, shortcut, label| {
        let style = if choice == selected {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default()
        };
        [
            Span::styled(padding, style),
            Span::styled(
                shortcut,
                style.add_modifier(Modifier::UNDERLINED | Modifier::BOLD),
            ),
            Span::styled(label, style),
            Span::styled(padding, style),
        ]
    };
    let (save, discard, gap) = if full_buttons {
        ("ave & quit", "iscard & quit", "      ")
    } else {
        ("ave", "iscard", "   ")
    };
    let buttons = action(QuitChoice::Save, "S", save)
        .into_iter()
        .chain([Span::raw(gap)])
        .chain(action(QuitChoice::Discard, "D", discard))
        .collect::<Vec<_>>();
    let mut lines = vec![
        Line::styled(
            "Quit with unsaved changes?",
            warning.add_modifier(Modifier::BOLD),
        ),
        Line::from(buttons),
    ];
    if full_buttons && screen.height >= 7 {
        lines.insert(0, Line::default());
        lines.insert(2, Line::default());
        lines.push(Line::default());
    }
    let prompt = Paragraph::new(lines).centered().wrap(Wrap { trim: true });
    let border = Block::bordered()
        .border_style(warning)
        .title(" ←→ / Enter ");
    let inner_width = width.saturating_sub(2);
    let framed_height = prompt.line_count(inner_width) + 2;
    let (prompt, height) = if inner_width > 0 && framed_height <= usize::from(screen.height) {
        (prompt.block(border), framed_height as u16)
    } else {
        // Use the border rows for text when the terminal is too short for the frame.
        let height = prompt.line_count(width).min(usize::from(screen.height)) as u16;
        (prompt, height)
    };

    let area = screen.centered(Constraint::Length(width), Constraint::Length(height));
    frame.render_widget(Clear, area);
    frame.render_widget(prompt, area);
}

fn render_confirm_modal(
    frame: &mut Frame<'_>,
    plan: &crate::engine::PlannedMutation,
    blockers: &[crate::error::ConfirmableBlocker],
    revised: bool,
    after_save: AfterSave,
    scroll: u16,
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
    if let Some(mcp) = &plan.mcp {
        for file in &mcp.files {
            for action in &file.actions {
                lines.push(Line::from(format!(
                    "• {} MCP server '{}' for {} at {}",
                    action.kind,
                    action.server,
                    file.target.agent_key(),
                    file.target.relative_path()
                )));
            }
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        match after_save {
            AfterSave::KeepEditing => "[y / Enter] Confirm save    [n / Esc] Keep editing",
            AfterSave::Quit => "[y / Enter] Confirm save and quit    [n / Esc] Keep editing",
        },
        Style::default().fg(Color::Yellow),
    )));
    let title = if plan
        .mcp
        .as_ref()
        .is_some_and(crate::mcp::plan::Plan::has_changes)
    {
        " Review Pending Actions "
    } else {
        " Confirm Destructive/Overwriting Action "
    };
    let modal = Paragraph::new(lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(title)
                .border_style(Style::default().fg(Color::Yellow)),
        )
        .wrap(Wrap { trim: false });
    let max_scroll = modal
        .line_count(area.width)
        .saturating_sub(usize::from(area.height));
    let modal = modal.scroll((scroll.min(max_scroll.min(u16::MAX as usize) as u16), 0));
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

fn render_partial_modal(
    frame: &mut Frame<'_>,
    summary: &crate::engine::ExecutionSummary,
    pending: &[String],
    error: &str,
    scroll: u16,
) {
    let area = centered_rect(76, 60, frame.area());
    frame.render_widget(Clear, area);
    let mut lines = vec![
        Line::from(error.to_owned()),
        Line::from(format!("Manifest saved: {}", summary.manifest_written)),
    ];
    let completed = crate::cli::render::format_summary(summary, None);
    lines.extend(
        completed
            .lines()
            .filter(|line| *line != "Already in sync (no changes).")
            .map(|line| Line::from(line.to_owned())),
    );
    lines.push(Line::from("Pending actions:"));
    lines.extend(
        pending
            .iter()
            .map(|action| Line::from(format!("• {action}"))),
    );
    lines.push(Line::from(
        "[↑ / ↓] Scroll    [Enter / Esc] Return to draft",
    ));
    let modal = Paragraph::new(lines)
        .block(
            Block::bordered()
                .title(" Apply Interrupted ")
                .border_style(Style::default().fg(Color::Yellow)),
        )
        .wrap(Wrap { trim: false });
    let max_scroll = modal
        .line_count(area.width)
        .saturating_sub(usize::from(area.height));
    frame.render_widget(
        modal.scroll((scroll.min(max_scroll.min(u16::MAX as usize) as u16), 0)),
        area,
    );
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
        Line::from("Stage actions: Space toggle · u update skill · S sync · i update .gitignore"),
        Line::from("Draft: s or Ctrl+S save · d discard · r refresh"),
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
