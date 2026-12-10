//! `ratatui` rendering for the catalog, project settings, previews, and overlays.

use agent_env::library::{Kind, TargetStatus};
use agent_env::mcp::registry::Connection;
use ratatui::Frame;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Margin, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, List, ListItem as MenuItem, ListState, Paragraph, Row, Table,
    TableState, Wrap,
};

use crate::tui::app::{
    AfterSave, AppState, ListItem, MainTab, ModalState, PendingSkillChange, StatusFilter, ViewMode,
};
use agent_env::engine::{EvaluatedSkill, RepairReason, SkillProvenance, SkillStatus};
use agent_env::git::GitAwareness;

/// Draws the complete TUI frame onto `frame`.
pub fn draw(frame: &mut Frame<'_>, app: &AppState) {
    draw_with_mouse_targets(frame, app);
}

#[derive(Default)]
pub(super) struct MouseTargets {
    pub(super) project_tab: Rect,
    pub(super) settings_tab: Rect,
    pub(super) main: Rect,
    pub(super) rows: TableRows,
    pub(super) search_input: Rect,
    pub(super) status_filter_button: Rect,
    pub(super) status_filter_options: TableRows,
    pub(super) preview_max_scroll: u16,
}

#[derive(Default)]
pub(super) struct TableRows {
    area: Rect,
    offset: usize,
}

impl TableRows {
    fn new(table: Rect, state: &TableState) -> Self {
        let mut area = table.inner(Margin::new(1, 1));
        // Rows begin below the one-line column header.
        area.y = area.y.saturating_add(1);
        area.height = area.height.saturating_sub(1);
        Self {
            area,
            offset: state.offset(),
        }
    }

    pub(super) fn row_at(&self, position: Position) -> Option<usize> {
        self.area
            .contains(position)
            .then(|| self.offset + usize::from(position.y - self.area.y))
    }

    pub(super) fn is_disclosure_column(&self, position: Position) -> bool {
        position.x == self.area.x
    }
}

pub(super) fn draw_with_mouse_targets(frame: &mut Frame<'_>, app: &AppState) -> MouseTargets {
    const TAB_BAR_HEIGHT: u16 = 1;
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
        .saturating_sub(TAB_BAR_HEIGHT + MIN_MAIN_HEIGHT + FOOTER_HEIGHT)
        .max(border_height + 1);
    let status_height = (content_height.max(1) + usize::from(border_height))
        .min(usize::from(max_status_height)) as u16;
    if content_height > usize::from(status_height - border_height) {
        status_frame = status_frame.title_bottom(" … ");
    }

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(TAB_BAR_HEIGHT),
            Constraint::Min(MIN_MAIN_HEIGHT),
            Constraint::Length(status_height),
            Constraint::Length(FOOTER_HEIGHT),
        ])
        .split(area);

    let [project_tab, settings_tab] = render_tabs(frame, app.tab, outer[0]);
    let mut targets = MouseTargets {
        project_tab,
        settings_tab,
        main: outer[1],
        ..MouseTargets::default()
    };
    match (app.tab, app.view_mode) {
        (MainTab::Project, ViewMode::List) => {
            (
                targets.rows,
                targets.search_input,
                targets.status_filter_button,
            ) = render_list_view(frame, app, targets.main);
        }
        (MainTab::Settings, ViewMode::List) => {
            targets.rows = render_settings(frame, app, targets.main);
        }
        (_, ViewMode::Preview) => {
            targets.preview_max_scroll = render_preview_view(frame, app, targets.main);
        }
    }

    frame.render_widget(status.block(status_frame), outer[2]);
    render_footer(frame, app, outer[3]);

    match &app.modal {
        ModalState::None => {}
        ModalState::StatusFilter { highlighted } => {
            targets.status_filter_options = render_status_filter(
                frame,
                targets.status_filter_button,
                app.status_filter,
                *highlighted,
            );
        }
        ModalState::Confirm {
            plan,
            blockers,
            revised,
            after_save,
            ..
        } => {
            render_confirm_modal(
                frame,
                app,
                plan,
                blockers,
                *revised,
                *after_save,
                app.preview_scroll,
            );
        }
        ModalState::HardError { title, blockers } => {
            render_hard_error_modal(frame, app, title, blockers);
        }
        ModalState::Partial {
            summary,
            pending,
            error,
        } => {
            render_partial_modal(frame, app, summary, pending, error, app.preview_scroll);
        }
        ModalState::Help => {
            render_help_modal(frame);
        }
    }
    targets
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

fn render_tabs(frame: &mut Frame<'_>, selected: MainTab, area: Rect) -> [Rect; 2] {
    let tab_label = |label, tab| {
        let style = if selected == tab {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        Span::styled(label, style)
    };
    let project = tab_label(" 1 Project ", MainTab::Project);
    let settings = tab_label(" 2 Settings ", MainTab::Settings);
    let project_width = project.width() as u16;
    let settings_width = settings.width() as u16;
    let tabs = Line::from(vec![project, Span::raw(" "), settings]);
    frame.render_widget(tabs, area);
    [
        area.intersection(Rect::new(area.x, area.y, project_width, 1)),
        area.intersection(Rect::new(
            area.x.saturating_add(project_width + 1),
            area.y,
            settings_width,
            1,
        )),
    ]
}

fn render_settings(frame: &mut Frame<'_>, app: &AppState, area: Rect) -> TableRows {
    let block = Block::bordered()
        .title(" Project settings ")
        .border_style(Style::default().fg(Color::Cyan));
    let (state, color) = gitignore_state(app);
    let gitignore = Row::new([
        Cell::from("Managed .gitignore"),
        Cell::from(state).style(Style::default().fg(color)),
    ]);

    let agents = app.state.agents.iter().map(|agent| {
        let (state, color) = if agent.project_disabled {
            ("Disabled", Color::DarkGray)
        } else {
            ("Active", Color::Green)
        };
        Row::new([
            Cell::from(agent.info.display_name.as_str()),
            Cell::from(state).style(Style::default().fg(color)),
        ])
    });
    let header = Row::new(["Setting / agent", "State"]).style(
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );
    let table = Table::new(
        std::iter::once(gitignore).chain(agents),
        [Constraint::Min(18), Constraint::Length(9)],
    )
    .header(header)
    .block(block)
    .row_highlight_style(
        Style::default()
            .bg(Color::Blue)
            .add_modifier(Modifier::BOLD),
    );
    let mut selection = TableState::default().with_selected(Some(app.settings_cursor));
    frame.render_stateful_widget(table, area, &mut selection);
    TableRows::new(area, &selection)
}

fn gitignore_state(app: &AppState) -> (&'static str, Color) {
    if app.manifest.gitignore {
        ("Enabled", Color::Green)
    } else {
        ("Disabled", Color::DarkGray)
    }
}

fn render_list_view(frame: &mut Frame<'_>, app: &AppState, area: Rect) -> (TableRows, Rect, Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(3)])
        .split(area);

    let filter_width = area.width.div_ceil(2).min(34);
    let [search_area, status_button] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(filter_width)]).areas(chunks[0]);
    render_search_input(frame, app, search_area);
    frame.render_widget(
        Paragraph::new(format!("▾ Status: {}", app.status_filter.label()))
            .block(Block::bordered())
            .style(Style::default().fg(Color::Cyan)),
        status_button,
    );

    let mut max_name_width: usize = "Name".len();
    let mcp_selection = app.mcp_selection();
    let rows: Vec<Row<'_>> = app
        .filtered_items
        .iter()
        .map(|item| match item {
            ListItem::Preset {
                name,
                missing,
                mcp_id,
            } => {
                let skill_enabled = app.manifest.presets.is_enabled(name);
                let mcp_row = mcp_id
                    .as_ref()
                    .and_then(|id| app.library.get(&Kind::McpPreset)?.get(id));
                let mcp_preset = mcp_id
                    .as_ref()
                    .and_then(|id| app.mcp_registry.presets.get(id));
                let mcp_enabled = mcp_row.is_some_and(|r| r.draft.enabled);

                let (plain, line) = preset_name_cell(app, item, name, *missing);
                max_name_width = max_name_width.max(plain.chars().count());

                let (enabled_char, enabled_color) = if mcp_id.is_some() {
                    match (skill_enabled, mcp_enabled) {
                        (true, true) => ("●", Color::Green),
                        (false, false) => ("○", Color::DarkGray),
                        _ => ("◐", Color::Yellow),
                    }
                } else if skill_enabled {
                    ("●", Color::Green)
                } else {
                    ("○", Color::DarkGray)
                };

                let skill_members = app.state.preset_members.get(name);
                let skill_total = skill_members.map_or(0, std::collections::BTreeSet::len);
                let skill_active = skill_members.map_or(0, |m| {
                    m.iter()
                        .filter(|s| app.state.effective_enabled.contains(*s))
                        .count()
                });
                let mcp_total = mcp_preset.map_or(0, |p| p.members.len());
                let mcp_active = mcp_preset.map_or(0, |p| {
                    p.members
                        .intersection(&mcp_selection.enabled_servers)
                        .count()
                });
                let total = skill_total + mcp_total;
                let active = skill_active + mcp_active;

                let pending = app.library[&Kind::SkillPreset][name].pending
                    || mcp_row.is_some_and(|r| r.pending);
                let (status_text, status_style) = if pending {
                    ("Pending".into(), Style::default().fg(Color::Cyan))
                } else if *missing {
                    ("Missing".into(), Style::default().fg(Color::Red))
                } else {
                    (format!("{active}/{total}"), Style::default())
                };
                let desc = app
                    .catalog
                    .find_preset(name)
                    .and_then(|p| p.description.as_deref())
                    .or_else(|| mcp_row.and_then(|r| r.description.as_deref()))
                    .unwrap_or("")
                    .replace('\n', " ");
                Row::new(vec![
                    Cell::from(line),
                    Cell::from(enabled_char).style(Style::default().fg(enabled_color)),
                    Cell::from(status_text).style(status_style),
                    Cell::from(desc).style(Style::default().fg(Color::DarkGray)),
                ])
            }
            ListItem::VirtualGroup { name } => {
                max_name_width = max_name_width.max(name.chars().count());
                Row::new(vec![
                    Cell::from(name.as_str()).style(Style::default().fg(Color::Cyan)),
                    Cell::from(""),
                    Cell::from(""),
                    Cell::from("Skills and MCP servers not covered by any preset")
                        .style(Style::default().fg(Color::DarkGray)),
                ])
            }
            ListItem::McpPreset { id } => {
                let row = &app.library[&Kind::McpPreset][id];
                let preset = app.mcp_registry.presets.get(id);
                let display_name = app.mcp_preset_name(id);
                let missing = preset.is_none();
                let (plain, line) = preset_name_cell(app, item, display_name, missing);
                max_name_width = max_name_width.max(plain.chars().count());
                let enabled = row.draft.enabled;
                let (enabled_char, enabled_color) = if enabled {
                    ("●", Color::Green)
                } else {
                    ("○", Color::DarkGray)
                };
                let (status_text, status_style) = if row.pending {
                    ("Pending".into(), Style::default().fg(Color::Cyan))
                } else if let Some(preset) = preset {
                    (
                        format!(
                            "{}/{}",
                            preset
                                .members
                                .intersection(&mcp_selection.enabled_servers)
                                .count(),
                            preset.members.len()
                        ),
                        Style::default(),
                    )
                } else if row.registry_unavailable {
                    (
                        "Registry unavailable".into(),
                        Style::default().fg(Color::Red),
                    )
                } else {
                    ("Missing".into(), Style::default().fg(Color::Red))
                };
                let desc = row.description.as_deref().unwrap_or("").replace('\n', " ");
                Row::new(vec![
                    Cell::from(line),
                    Cell::from(enabled_char).style(Style::default().fg(enabled_color)),
                    Cell::from(status_text).style(status_style),
                    Cell::from(desc).style(Style::default().fg(Color::DarkGray)),
                ])
            }
            ListItem::McpServer { id, .. } => {
                let row = &app.library[&Kind::McpServer][id];
                let server = app.mcp_registry.servers.get(id);
                let display_name = app.mcp_server_name(id);
                let (plain, line) = member_name_cell('M', Color::LightBlue, display_name);
                max_name_width = max_name_width.max(plain.chars().count());
                let (enabled_char, enabled_color) = if !row.editable {
                    ("—", Color::DarkGray)
                } else if mcp_selection.enabled_servers.contains(id) {
                    ("●", Color::Green)
                } else {
                    ("○", Color::DarkGray)
                };
                let (status_text, status_color) = mcp_server_table_status(row, server.is_some());
                let desc = row
                    .description
                    .as_deref()
                    .map(|d| d.replace('\n', " "))
                    .or_else(|| server.map(mcp_connection_summary))
                    .unwrap_or_default();
                Row::new(vec![
                    Cell::from(line),
                    Cell::from(enabled_char).style(Style::default().fg(enabled_color)),
                    Cell::from(status_text).style(Style::default().fg(status_color)),
                    Cell::from(desc).style(Style::default().fg(Color::DarkGray)),
                ])
            }
            ListItem::Skill { name, .. } => {
                let skill = app.displayed_skill(name);
                let (enabled_char, enabled_color) = if !app.library[&Kind::Skill][name].editable {
                    ("—", Color::DarkGray)
                } else if app.library[&Kind::Skill][name].draft.enabled {
                    ("●", Color::Green)
                } else {
                    ("○", Color::DarkGray)
                };
                let (status_text, status_color) = if app.pending_skill_change(name).is_some() {
                    ("Pending", Color::Cyan)
                } else {
                    match app.library[&Kind::Skill][name]
                        .saved_skill_status
                        .as_ref()
                        .unwrap_or(&skill.status)
                    {
                        SkillStatus::EnabledNeedRepair(_) => ("NeedRepair", Color::Yellow),
                        SkillStatus::EnabledOutdated => ("Outdated", Color::Yellow),
                        SkillStatus::EnabledModified => ("Modified", Color::Yellow),
                        SkillStatus::ConflictUnmanaged => ("Conflict", Color::Red),
                        SkillStatus::MissingFromLibrary => ("Missing", Color::Red),
                        SkillStatus::Stale { .. } => ("Stale", Color::Red),
                        SkillStatus::DisabledOverride => ("Override", Color::DarkGray),
                        SkillStatus::Unmanaged => ("Unmanaged", Color::Gray),
                        SkillStatus::EnabledInSync
                        | SkillStatus::GlobalOnly
                        | SkillStatus::LibraryOnly => ("", Color::DarkGray),
                    }
                };
                let desc = skill
                    .catalog_entry
                    .as_ref()
                    .and_then(|i| i.description.as_deref())
                    .unwrap_or("")
                    .replace('\n', " ");
                let (plain, line) = member_name_cell('S', Color::Green, name);
                max_name_width = max_name_width.max(plain.chars().count());
                Row::new(vec![
                    Cell::from(line),
                    Cell::from(enabled_char).style(Style::default().fg(enabled_color)),
                    Cell::from(status_text).style(Style::default().fg(status_color)),
                    Cell::from(desc).style(Style::default().fg(Color::DarkGray)),
                ])
            }
        })
        .collect();

    let header = Row::new(["Name", "On", "Status", "Description"]).style(
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );

    let name_col_width = u16::try_from(max_name_width.clamp(4, 48)).unwrap_or(48);
    let widths = [
        Constraint::Length(name_col_width),
        Constraint::Length(2),
        Constraint::Length(11),
        Constraint::Fill(1),
    ];

    let table_widget = Table::new(rows, widths)
        .header(header)
        .column_spacing(1)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Presets, Skills & MCP ")
                .border_style(Style::default().fg(Color::Cyan)),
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
    (
        TableRows::new(chunks[1], &table_state),
        search_area,
        status_button,
    )
}

fn render_search_input(frame: &mut Frame<'_>, app: &AppState, area: Rect) {
    let border_color = if app.search_cursor.is_some() {
        Color::Cyan
    } else {
        Color::DarkGray
    };
    let block = Block::bordered()
        .title(" Filter ")
        .border_style(Style::default().fg(border_color));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.is_empty() {
        return;
    }
    let (text, scroll) = if let Some(cursor) = app.search_cursor {
        let caret = Span::raw(&app.search_query[..cursor]).width();
        let offset = caret.saturating_sub(usize::from(inner.width - 1));
        if matches!(app.modal, ModalState::None) {
            frame.set_cursor_position((inner.x + (caret - offset) as u16, inner.y));
        }
        (Span::raw(app.search_query.as_str()), offset)
    } else if app.search_query.is_empty() {
        (
            Span::styled(
                "Search skills and MCP…",
                Style::default().fg(Color::DarkGray),
            ),
            0,
        )
    } else {
        (Span::raw(app.search_query.as_str()), 0)
    };
    frame.render_widget(
        Paragraph::new(text).scroll((0, u16::try_from(scroll).unwrap_or(u16::MAX))),
        inner,
    );
}

fn render_status_filter(
    frame: &mut Frame<'_>,
    anchor: Rect,
    applied: StatusFilter,
    highlighted: StatusFilter,
) -> TableRows {
    let viewport = frame.area();
    let width = viewport.width.min(26);
    let height = StatusFilter::OPTIONS.len() as u16 + 2;
    let below = viewport.bottom().saturating_sub(anchor.bottom());
    let above = anchor.y.saturating_sub(viewport.y);
    let (y, height) = if below >= height || below >= above {
        (anchor.bottom(), below.min(height))
    } else {
        (anchor.y - above.min(height), above.min(height))
    };
    let area = Rect::new(anchor.x.min(viewport.right() - width), y, width, height);
    let block = if height >= 3 && width >= 3 {
        Block::bordered().border_style(Style::default().fg(Color::Cyan))
    } else {
        Block::default()
    };
    let rows = block.inner(area);
    let options = StatusFilter::OPTIONS.map(|filter| {
        let mark = if filter == applied { "✓ " } else { "  " };
        MenuItem::new(format!("{mark}{}", filter.label()))
    });
    let menu = List::new(options)
        .block(block)
        .highlight_style(Style::default().bg(Color::Blue).fg(Color::White));
    let mut selection = ListState::default().with_selected(Some(highlighted.index()));
    frame.render_widget(Clear, area);
    frame.render_stateful_widget(menu, area, &mut selection);
    TableRows {
        area: rows,
        offset: selection.offset(),
    }
}

fn preset_name_cell(
    app: &AppState,
    item: &ListItem,
    name: &str,
    missing: bool,
) -> (String, Line<'static>) {
    let prefix = match app.preset_is_folded(item) {
        Some(false) => "▾ ",
        Some(true) => "▸ ",
        None => "  ",
    };
    let plain = format!("{prefix}{name}");
    let name_style = if missing {
        Style::default().fg(Color::Red)
    } else {
        Style::default().fg(Color::Magenta)
    };
    let line = Line::from(vec![
        Span::styled(prefix, Style::default().fg(Color::DarkGray)),
        Span::styled(name.to_owned(), name_style),
    ]);
    (plain, line)
}

fn member_name_cell(marker: char, marker_color: Color, name: &str) -> (String, Line<'static>) {
    let plain = format!("  |- {marker} {name}");
    let line = Line::from(vec![
        Span::styled("  |- ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            marker.to_string(),
            Style::default()
                .fg(marker_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!(" {name}")),
    ]);
    (plain, line)
}

fn render_preview_view(frame: &mut Frame<'_>, app: &AppState, area: Rect) -> u16 {
    let mut lines: Vec<Line<'_>> = Vec::new();

    if app.tab == MainTab::Settings
        && let Some(agent) = app.selected_agent()
    {
        lines.push(Line::from(Span::styled(
            format!("Agent: {} ({})", agent.info.display_name, agent.info.key),
            Style::default().add_modifier(Modifier::BOLD),
        )));
        if agent.target_dir.is_empty() || agent.target_dir == ".agents/skills" {
            lines.push(Line::from("Target: MCP only"));
        } else {
            lines.push(Line::from(format!("Target dir: {}", agent.target_dir)));
        }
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
            "Canonical skills stay in .agents/skills/. Agent settings control relative symlinks and eligible MCP deployments.",
        ));
    } else if app.tab == MainTab::Project
        && let Some(item) = app.selected_item()
    {
        match item {
            ListItem::Preset {
                name,
                missing,
                mcp_id,
            } => {
                lines.push(Line::from(Span::styled(
                    if mcp_id.is_some() {
                        format!("Preset (S + M): {name}")
                    } else {
                        format!("Preset (S): {name}")
                    },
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
                        "Skill preset enabled: {}",
                        app.manifest.presets.is_enabled(name)
                    )));
                    lines.push(Line::from(""));
                    lines.push(Line::from("Member skills (S):"));
                    if let Some(members) = app.state.preset_members.get(name) {
                        if members.is_empty() {
                            lines.push(Line::from("  (none)"));
                        }
                        for m in members {
                            let st = app
                                .pending_skill_change(m)
                                .map(PendingSkillChange::label)
                                .or_else(|| app.state.skills.get(m).map(|s| s.status.label()))
                                .unwrap_or("Unknown");
                            lines.push(Line::from(format!("  - S {m}: {st}")));
                        }
                    }
                }
                if let Some(mcp_id) = mcp_id
                    && let Some(mcp_preset) = app.mcp_registry.presets.get(mcp_id)
                {
                    let mcp_row = &app.library[&Kind::McpPreset][mcp_id];
                    lines.push(Line::from(""));
                    if let Some(desc) = &mcp_preset.description {
                        lines.push(Line::from(format!("MCP preset description: {desc}")));
                    }
                    lines.push(Line::from(format!(
                        "MCP preset enabled: {}",
                        mcp_row.draft.enabled
                    )));
                    lines.push(Line::from("Member servers (M):"));
                    if mcp_preset.members.is_empty() {
                        lines.push(Line::from("  (none)"));
                    }
                    for member in &mcp_preset.members {
                        let member_row = &app.library[&Kind::McpServer][member];
                        let st = mcp_server_preview_status(app, member, member_row);
                        lines.push(Line::from(format!(
                            "  - M {}: {st}",
                            app.mcp_server_name(member)
                        )));
                    }
                }
            }
            ListItem::VirtualGroup { .. } => {}
            ListItem::McpPreset { id } => {
                let row = &app.library[&Kind::McpPreset][id];
                let display_name = app.mcp_preset_name(id);
                lines.push(Line::from(Span::styled(
                    format!("Preset (M): {display_name}"),
                    Style::default().add_modifier(Modifier::BOLD),
                )));
                if row.registry_unavailable {
                    lines.push(Line::from(Span::styled(
                        "Status: Registry unavailable",
                        Style::default().fg(Color::Red),
                    )));
                } else if let Some(preset) = app.mcp_registry.presets.get(id) {
                    if let Some(desc) = &preset.description {
                        lines.push(Line::from(format!("Description: {desc}")));
                    }
                    lines.push(Line::from(format!(
                        "Enabled in project: {}",
                        row.draft.enabled
                    )));
                    lines.push(Line::from(""));
                    lines.push(Line::from("Member servers (M):"));
                    if preset.members.is_empty() {
                        lines.push(Line::from("  (none)"));
                    }
                    for member in &preset.members {
                        let member_row = &app.library[&Kind::McpServer][member];
                        let st = mcp_server_preview_status(app, member, member_row);
                        lines.push(Line::from(format!(
                            "  - M {}: {st}",
                            app.mcp_server_name(member)
                        )));
                    }
                } else {
                    lines.push(Line::from(Span::styled(
                        "Status: Missing Preset (absent from local MCP registry)",
                        Style::default().fg(Color::Red),
                    )));
                }
            }
            ListItem::McpServer { id, .. } => {
                let row = &app.library[&Kind::McpServer][id];
                let display_name = app.mcp_server_name(id);
                lines.push(Line::from(Span::styled(
                    format!("M {display_name}"),
                    Style::default().add_modifier(Modifier::BOLD),
                )));
                lines.push(Line::from(format!(
                    "Status: {}",
                    mcp_server_preview_status(app, id, row)
                )));
                if let Some(server) = app.mcp_registry.servers.get(id) {
                    if let Some(desc) = &server.description {
                        lines.push(Line::from(format!("Description: {desc}")));
                    }
                    match &server.connection {
                        Connection::Stdio { env, .. } => {
                            lines.push(Line::from("Transport: stdio"));
                            lines.push(Line::from(format!(
                                "Command: {}",
                                mcp_connection_summary(server)
                            )));
                            if !env.is_empty() {
                                let vars: Vec<_> = env
                                    .iter()
                                    .map(|(dest, src)| format!("{dest} <- ${src}"))
                                    .collect();
                                lines.push(Line::from(format!(
                                    "Environment mappings: {}",
                                    vars.join(", ")
                                )));
                            }
                        }
                        Connection::Http {
                            url,
                            bearer_token_env_var,
                            header_env,
                        } => {
                            lines.push(Line::from("Transport: Streamable HTTP"));
                            lines.push(Line::from(format!("Endpoint: {url}")));
                            if let Some(var) = bearer_token_env_var {
                                lines.push(Line::from(format!("Bearer token env: ${var}")));
                            }
                            if !header_env.is_empty() {
                                let headers: Vec<_> = header_env
                                    .iter()
                                    .map(|(header, src)| format!("{header} <- ${src}"))
                                    .collect();
                                lines.push(Line::from(format!(
                                    "Header mappings: {}",
                                    headers.join(", ")
                                )));
                            }
                        }
                    }
                }
                let presets = mcp_server_preset_names(app, id);
                if !presets.is_empty() {
                    lines.push(Line::from(format!("Presets: {}", presets.join(", "))));
                }
                lines.push(Line::from(""));
                let mut any_target = false;
                for file in app.mcp_plan.iter().flat_map(|plan| &plan.files) {
                    if let Some(status) = file.statuses.get(id) {
                        any_target = true;
                        lines.push(Line::from(format!(
                            "  - {} ({}): {}",
                            file.target.agent_key(),
                            file.target.relative_path(),
                            status.label()
                        )));
                    }
                    for action in file.actions.iter().filter(|action| &action.server == id) {
                        any_target = true;
                        lines.push(Line::from(format!(
                            "  - {} ({}): {}",
                            file.target.agent_key(),
                            file.target.relative_path(),
                            action.kind
                        )));
                    }
                }
                if !any_target && row.draft.enabled {
                    lines.push(Line::from(
                        "No eligible active MCP target agents in this project.",
                    ));
                }
            }
            ListItem::Skill { name, .. } => {
                let skill = app.displayed_skill(name);
                lines.push(Line::from(Span::styled(
                    format!("S {name}"),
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
    } else if app.tab == MainTab::Settings {
        lines.push(Line::from("No agent selected."));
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
        .wrap(Wrap { trim: false });
    let max_scroll = preview
        .line_count(area.width.saturating_sub(2))
        .saturating_sub(usize::from(area.height));
    let max_scroll = u16::try_from(max_scroll).unwrap_or(u16::MAX);
    frame.render_widget(
        preview.scroll((app.preview_scroll.min(max_scroll), 0)),
        area,
    );
    max_scroll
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
    if app.tab == MainTab::Settings && app.gitignore_selected() {
        let (status_label, status_color) = gitignore_state(app);
        let git_status = match app.state.git_awareness {
            GitAwareness::NotARepo => "No Git repository.",
            GitAwareness::NoManagedSkills => "No managed skills.",
            GitAwareness::Ignored => "Git: ignored.",
            GitAwareness::Tracked => "Git: tracked.",
            GitAwareness::UntrackedOrMixed { .. } => "Git: untracked or mixed.",
        };
        let action = if app.manifest.gitignore {
            "Space to disable and remove the managed block on save."
        } else {
            "Space to enable and add the managed block on save."
        };
        return SelectedStatusLine {
            subject: "Managed .gitignore".into(),
            status_label,
            status_color,
            detail: format!("{git_status} {action}"),
        };
    }

    if app.tab == MainTab::Settings {
        if let Some(agent) = app.selected_agent() {
            let subject = format!("{} ({})", agent.info.display_name, agent.info.key);
            if agent.target_dir.is_empty() || agent.target_dir == ".agents/skills" {
                return SelectedStatusLine {
                    subject,
                    status_label: if agent.project_disabled { "MCP disabled" } else { "MCP active" },
                    status_color: if agent.project_disabled { Color::DarkGray } else { Color::Green },
                    detail: "Space changes MCP targeting. Canonical skills stay available in .agents/skills/.".into(),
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
                        "symlinks excluded for {} (Space to enable)",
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
        ListItem::McpPreset { id } => describe_mcp_preset_status(app, id),
        ListItem::McpServer { id, .. } => describe_mcp_server_status(app, id),
        ListItem::Preset {
            name,
            missing,
            mcp_id,
        } => {
            if let Some(mcp_id) = mcp_id {
                return describe_paired_preset_status(app, name, mcp_id);
            }
            let subject = format!("Preset {name}");
            if *missing {
                return SelectedStatusLine {
                    subject,
                    status_label: "Missing Preset",
                    status_color: Color::Red,
                    detail: "enabled in .agent-env.toml, not found in local Skills Manager (stale cleanup paused)"
                        .to_string(),
                };
            }

            let enabled = app.manifest.presets.is_enabled(name);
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
                                "{active}/{total} skills active, {drifted} drifted/need repair (r to repair)"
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
            app.displayed_skill(name),
            app.state.any_missing_preset,
            app.pending_skill_change(name),
        ),
    }
}

fn mcp_connection_summary(server: &agent_env::mcp::registry::Server) -> String {
    match &server.connection {
        Connection::Stdio { command, args, .. } => {
            if args.is_empty() {
                format!("stdio: {command}")
            } else {
                format!("stdio: {command} {}", args.join(" "))
            }
        }
        Connection::Http { url, .. } => format!("http: {url}"),
    }
}

fn mcp_server_preset_names(app: &AppState, server_id: &str) -> Vec<String> {
    app.mcp_registry
        .presets
        .iter()
        .filter(|(_, preset)| preset.members.contains(server_id))
        .map(|(preset_id, _)| app.mcp_preset_name(preset_id).to_owned())
        .collect()
}

fn mcp_server_active_preset_names(app: &AppState, server_id: &str) -> Vec<String> {
    app.mcp_registry
        .presets
        .iter()
        .filter(|(preset_id, preset)| {
            app.manifest
                .presets
                .is_enabled(app.mcp_registry.preset_key(preset_id))
                && preset.members.contains(server_id)
        })
        .map(|(preset_id, _)| app.mcp_preset_name(preset_id).to_owned())
        .collect()
}

fn mcp_server_table_status(row: &agent_env::library::Row, defined: bool) -> (&'static str, Color) {
    if row.pending {
        ("Pending", Color::Cyan)
    } else if row.registry_unavailable {
        ("Registry unavailable", Color::Red)
    } else if !defined {
        ("Missing", Color::Red)
    } else if row
        .targets
        .values()
        .any(|status| *status == TargetStatus::Conflict)
    {
        ("Conflict", Color::Red)
    } else if row
        .targets
        .values()
        .any(|status| *status == TargetStatus::Unsupported)
    {
        ("Unsupported", Color::Red)
    } else if row.draft.disabled {
        ("Override", Color::DarkGray)
    } else if row.repair {
        ("NeedRepair", Color::Yellow)
    } else if row.draft.enabled && row.targets.is_empty() {
        ("No target", Color::Yellow)
    } else {
        ("", Color::DarkGray)
    }
}

fn mcp_server_preview_status(
    app: &AppState,
    id: &str,
    row: &agent_env::library::Row,
) -> &'static str {
    let defined = app.mcp_registry.servers.contains_key(id);
    let (short, _) = mcp_server_table_status(row, defined);
    match short {
        "Pending" => "Pending",
        "Registry unavailable" => "Registry unavailable",
        "Missing" => "Missing from Registry",
        "Conflict" => "Conflict",
        "Unsupported" => "Unsupported mapping",
        "Override" => "Disabled (Override)",
        "NeedRepair" => "Enabled (NeedRepair)",
        "No target" => "Enabled (No eligible target)",
        _ if row.draft.enabled => "Enabled (In Sync)",
        _ => "Available in Registry",
    }
}

fn describe_paired_preset_status(app: &AppState, name: &str, mcp_id: &str) -> SelectedStatusLine {
    let subject = format!("Preset {name}");
    let skill_enabled = app.manifest.presets.is_enabled(name);
    let mcp_row = &app.library[&Kind::McpPreset][mcp_id];
    let mcp_enabled = mcp_row.draft.enabled;

    let skill_members = app.state.preset_members.get(name);
    let skill_total = skill_members.map_or(0, std::collections::BTreeSet::len);
    let skill_active = skill_members.map_or(0, |m| {
        m.iter()
            .filter(|s| app.state.effective_enabled.contains(*s))
            .count()
    });
    let mcp_preset = app.mcp_registry.presets.get(mcp_id);
    let mcp_selection = app.mcp_selection();
    let mcp_total = mcp_preset.map_or(0, |p| p.members.len());
    let mcp_active = mcp_preset.map_or(0, |p| {
        p.members
            .intersection(&mcp_selection.enabled_servers)
            .count()
    });

    let drifted = skill_members.map_or(0, |m| m.iter().filter(|s| app.skill_is_drifted(s)).count())
        + mcp_preset.map_or(0, |p| {
            p.members
                .iter()
                .filter(|id| {
                    app.library
                        .get(&Kind::McpServer)
                        .and_then(|s| s.get(*id))
                        .is_some_and(|r| r.repair)
                })
                .count()
        });
    let pending = app.library[&Kind::SkillPreset][name].pending
        || mcp_row.pending
        || skill_members.is_some_and(|m| m.iter().any(|s| app.pending_skill_change(s).is_some()))
        || mcp_preset.is_some_and(|p| {
            p.members.iter().any(|id| {
                app.library
                    .get(&Kind::McpServer)
                    .and_then(|s| s.get(id))
                    .is_some_and(|r| r.pending)
            })
        });

    let summary =
        format!("{skill_active}/{skill_total} skill(s), {mcp_active}/{mcp_total} MCP server(s)");
    if pending {
        return SelectedStatusLine {
            subject,
            status_label: "Pending",
            status_color: Color::Cyan,
            detail: format!("{summary} enabled in draft, pending save"),
        };
    }

    match (skill_enabled, mcp_enabled) {
        (true, true) => {
            if drifted > 0 {
                SelectedStatusLine {
                    subject,
                    status_label: "Enabled",
                    status_color: Color::Yellow,
                    detail: format!(
                        "{summary} active, {drifted} drifted/need repair (r to repair)"
                    ),
                }
            } else if skill_active == skill_total && mcp_active == mcp_total {
                SelectedStatusLine {
                    subject,
                    status_label: "Enabled",
                    status_color: Color::Green,
                    detail: format!("{summary} active and in sync"),
                }
            } else {
                SelectedStatusLine {
                    subject,
                    status_label: "Partial",
                    status_color: Color::Yellow,
                    detail: format!("{summary} active"),
                }
            }
        }
        (false, false) => {
            if skill_active > 0 || mcp_active > 0 {
                SelectedStatusLine {
                    subject,
                    status_label: "Disabled (Partial)",
                    status_color: Color::Yellow,
                    detail: format!("{summary} enabled independently (Space to enable both)"),
                }
            } else {
                SelectedStatusLine {
                    subject,
                    status_label: "Disabled",
                    status_color: Color::DarkGray,
                    detail: format!(
                        "{skill_total} skill(s) and {mcp_total} MCP server(s) available (Space to enable)"
                    ),
                }
            }
        }
        (true, false) => SelectedStatusLine {
            subject,
            status_label: "Partially enabled",
            status_color: Color::Yellow,
            detail: format!(
                "skill preset enabled, MCP preset disabled · {summary} (Space to enable both)"
            ),
        },
        (false, true) => SelectedStatusLine {
            subject,
            status_label: "Partially enabled",
            status_color: Color::Yellow,
            detail: format!(
                "MCP preset enabled, skill preset disabled · {summary} (Space to enable both)"
            ),
        },
    }
}

fn describe_mcp_preset_status(app: &AppState, id: &str) -> SelectedStatusLine {
    let row = &app.library[&Kind::McpPreset][id];
    let subject = format!("Preset {}", app.mcp_preset_name(id));
    if row.registry_unavailable {
        return SelectedStatusLine {
            subject,
            status_label: "Registry unavailable",
            status_color: Color::Red,
            detail: "MCP registry could not be read (R to refresh)".into(),
        };
    }
    let Some(preset) = app.mcp_registry.presets.get(id) else {
        return SelectedStatusLine {
            subject,
            status_label: "Missing Preset",
            status_color: Color::Red,
            detail: "enabled in .agent-env.toml, not found in local MCP registry".into(),
        };
    };

    let selection = app.mcp_selection();
    let total = preset.members.len();
    let active = preset
        .members
        .intersection(&selection.enabled_servers)
        .count();
    let overridden = preset
        .members
        .iter()
        .filter(|member| selection.disabled_servers.contains(*member))
        .count();
    let drifted = preset
        .members
        .iter()
        .filter(|member| {
            app.library
                .get(&Kind::McpServer)
                .and_then(|servers| servers.get(*member))
                .is_some_and(|server| server.repair)
        })
        .count();
    let pending = usize::from(row.pending)
        + preset
            .members
            .iter()
            .filter(|member| {
                app.library
                    .get(&Kind::McpServer)
                    .and_then(|servers| servers.get(*member))
                    .is_some_and(|server| server.pending)
            })
            .count();

    if pending > 0 {
        let mut notes = vec![format!(
            "{active}/{total} server(s) enabled in draft, pending save"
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

    if row.draft.enabled {
        if total == 0 {
            SelectedStatusLine {
                subject,
                status_label: "Enabled",
                status_color: Color::Green,
                detail: "0 member servers in MCP registry".into(),
            }
        } else if active == total {
            let (status_color, detail) = if drifted > 0 {
                (
                    Color::Yellow,
                    format!(
                        "{active}/{total} server(s) active, {drifted} drifted/need repair (r to repair)"
                    ),
                )
            } else {
                (
                    Color::Green,
                    format!("{active}/{total} server(s) active and in sync"),
                )
            };
            SelectedStatusLine {
                subject,
                status_label: "Enabled",
                status_color,
                detail,
            }
        } else {
            let mut notes = vec![format!("{active}/{total} server(s) active")];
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
                "{active}/{total} member server(s) enabled independently (Space to enable preset)"
            ),
        }
    } else {
        SelectedStatusLine {
            subject,
            status_label: "Disabled",
            status_color: Color::DarkGray,
            detail: format!("{total} member server(s) available (Space to enable)"),
        }
    }
}

fn describe_mcp_server_status(app: &AppState, id: &str) -> SelectedStatusLine {
    let row = &app.library[&Kind::McpServer][id];
    let subject = format!("M {}", app.mcp_server_name(id));
    let defined = app.mcp_registry.servers.contains_key(id);
    let (short, color) = mcp_server_table_status(row, defined);

    let (status_label, status_color, primary) = match short {
        "Pending" => (
            "Pending",
            Color::Cyan,
            "Press s to save the draft".to_string(),
        ),
        "Registry unavailable" => (
            "Registry unavailable",
            Color::Red,
            "MCP registry could not be read (R to refresh)".to_string(),
        ),
        "Missing" => (
            "Missing from Registry",
            Color::Red,
            "requested server is missing from local MCP registry".to_string(),
        ),
        "Conflict" => (
            "Conflict",
            Color::Red,
            "conflicting native MCP entry detected (Enter to inspect target files)".to_string(),
        ),
        "Unsupported" => (
            "Unsupported",
            Color::Red,
            "transport or credential mapping is unsupported on a target agent".to_string(),
        ),
        "Override" => (
            "Disabled (Override)",
            Color::DarkGray,
            "excluded via [mcps] override (`false`) over enabled preset (Space to re-enable)"
                .to_string(),
        ),
        "NeedRepair" => (
            "Enabled (NeedRepair)",
            Color::Yellow,
            "native agent configuration needs reconciliation (r to repair)".to_string(),
        ),
        "No target" => (
            "Enabled (No target)",
            Color::Yellow,
            "selected in manifest, but no active project agent supports MCP deployment".to_string(),
        ),
        _ if row.draft.enabled => {
            let deployed = row
                .targets
                .values()
                .filter(|&&status| status == TargetStatus::Deployed)
                .count();
            (
                "Enabled (In Sync)",
                Color::Green,
                format!("native config synced across {deployed} target agent(s)"),
            )
        }
        _ => (
            "Available",
            color,
            "available in local MCP registry, not enabled in this project (Space to enable)"
                .to_string(),
        ),
    };

    let mut parts = vec![primary];
    let active_presets = mcp_server_active_preset_names(app, id);
    if !active_presets.is_empty() && !row.draft.disabled {
        parts.push(format!("via preset {}", active_presets.join(", ")));
    } else if row.draft.direct {
        parts.push("explicitly enabled".to_string());
    }

    SelectedStatusLine {
        subject,
        status_label,
        status_color,
        detail: parts.join(" · "),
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
                "Press r to repair this skill"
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
                "{} (r to repair)",
                format_repair_reasons(&skill.name, reasons)
            )
        }
        SkillStatus::EnabledOutdated => {
            let has_link_issues = !skill.missing_links.is_empty()
                || !skill.foreign_links.is_empty()
                || !skill.obsolete_links.is_empty();
            if has_link_issues {
                "central library has a newer version and links need repair (r to repair this skill)"
                    .to_string()
            } else {
                "central library has a newer version; local copy unmodified (r to update)"
                    .to_string()
            }
        }
        SkillStatus::EnabledModified => {
            "locally edited in .agents/skills/; press r to review overwrite".to_string()
        }
        SkillStatus::Stale { on_disk } => {
            if any_missing_preset {
                "no longer enabled; cleanup paused due to missing preset".to_string()
            } else if *on_disk {
                "no longer enabled; deployed copy remains on disk (r to clean up)".to_string()
            } else {
                "no longer enabled; orphaned ledger/links remain (r to clean up)".to_string()
            }
        }
        SkillStatus::DisabledOverride => {
            "excluded via [skills] disabled overriding enabled preset (Space to re-enable)"
                .to_string()
        }
        SkillStatus::Unmanaged => format!(
            "project-local skill in .agents/skills/{} not managed by agent-env (read-only)",
            skill.name
        ),
        SkillStatus::GlobalOnly => format!(
            "deployed globally ({global_agents}), not enabled in this project (Space to enable)"
        ),
        SkillStatus::LibraryOnly => {
            "available in central library, not enabled in this project (Space to enable)"
                .to_string()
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
        subject: format!("S {}", skill.name),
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
    let hints = match (app.tab, app.view_mode) {
        (MainTab::Settings, ViewMode::List) => "↑/↓: select · Space: toggle · Enter: agent details",
        (MainTab::Settings, ViewMode::Preview) => {
            "j/k: scroll · Space: toggle agent · Esc: back · ?: help"
        }
        (MainTab::Project, ViewMode::List)
            if app
                .selected_item()
                .is_some_and(|item| app.preset_is_folded(item).is_some()) =>
        {
            "j/k: move · ←/→: fold/unfold · Enter: preview · Space: toggle · r: repair · /: search · t: status · ?: help"
        }
        (MainTab::Project, ViewMode::List) => {
            "j/k: move · Enter: preview · Space: toggle · r: repair · /: search · t: status · ?: help"
        }
        (MainTab::Project, ViewMode::Preview) => {
            "j/k: scroll · J/K: page · g: top · Space: toggle · r: repair · Esc: back · ?: help"
        }
    };
    let toast = app
        .toast
        .as_deref()
        .map_or_else(String::new, |msg| app.display_message(msg));
    let widget = Paragraph::new(vec![
        Line::from(Span::styled(hints, Style::default().fg(Color::DarkGray))),
        Line::from(Span::styled(toast, Style::default().fg(Color::Yellow))),
    ]);
    frame.render_widget(widget, area);
}

fn render_confirm_modal(
    frame: &mut Frame<'_>,
    app: &AppState,
    plan: &agent_env::engine::PlannedMutation,
    blockers: &[agent_env::blocker::ConfirmableBlocker],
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
        lines.push(Line::from(format!(
            "• {}",
            app.display_message(&b.to_string())
        )));
    }
    if let Some(mcp) = &plan.mcp {
        for file in &mcp.files {
            for action in &file.actions {
                lines.push(Line::from(format!(
                    "• {} MCP server '{}' for {} at {}",
                    action.kind,
                    app.mcp_server_name(&action.server),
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
            AfterSave::Immediate => "[y / Enter] Apply    [n / Esc] Cancel",
        },
        Style::default().fg(Color::Yellow),
    )));
    let title = if plan
        .mcp
        .as_ref()
        .is_some_and(agent_env::mcp::plan::Plan::has_changes)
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
    app: &AppState,
    title: &str,
    blockers: &[agent_env::blocker::HardBlocker],
) {
    let area = centered_rect(76, 55, frame.area());
    frame.render_widget(Clear, area);
    let mut lines = Vec::new();
    for b in blockers {
        lines.push(Line::from(format!(
            "• {}",
            app.display_message(&b.to_string())
        )));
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
    app: &AppState,
    summary: &agent_env::engine::ExecutionSummary,
    pending: &[String],
    error: &str,
    scroll: u16,
) {
    let area = centered_rect(76, 60, frame.area());
    frame.render_widget(Clear, area);
    let mut lines = vec![
        Line::from(app.display_message(error)),
        Line::from(format!("Manifest saved: {}", summary.manifest_written)),
    ];
    let completed = crate::cli::render::format_summary(summary, None);
    lines.extend(
        completed
            .lines()
            .filter(|line| *line != "Already in sync (no changes).")
            .map(|line| Line::from(app.display_message(line))),
    );
    lines.push(Line::from("Pending actions:"));
    lines.extend(
        pending
            .iter()
            .map(|action| Line::from(format!("• {}", app.display_message(action)))),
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
        Line::from("Mouse: click tabs, rows, or preset arrows · wheel to scroll"),
        Line::from(
            "Preview: j/k or ↑/↓ scroll · J/K or PgUp/PgDn page · g top · Esc return to list",
        ),
        Line::from("Settings: j/k select · Space toggle · Enter agent details"),
        Line::from("Filter: / or click to type · Enter keep · Esc clear"),
        Line::from("Status: t or click to open · ↑/↓ select · Enter apply · Esc close"),
        Line::from("Project: ←/→ fold/unfold preset · Space toggle · r repair selected item"),
        Line::from("Refresh: R reread the catalog and project"),
        Line::from("General: 1 Project · 2 Settings · Tab switch tabs · ? help · q quit"),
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
