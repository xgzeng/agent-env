//! Main catalog table, fuzzy filter box, and status filter dropdown.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, List, ListItem as MenuItem, ListState, Paragraph, Row, Table,
    TableState,
};

use agent_env::ResourceKind;
use agent_env::mcp::health::Availability;
use agent_env::project::McpSelection;
use agent_env::project::SkillStatus;

use crate::tui::app::{AppState, ListItem, ModalState, StatusFilter};

use super::TableRows;
use super::status::{McpServerStatus, preset_counts};

pub(super) fn render_list_view(
    frame: &mut Frame<'_>,
    app: &AppState,
    area: Rect,
) -> (TableRows, Rect, Rect) {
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

    let mcp_selection = app.mcp_selection();
    let mut max_name_width = "Name".len();
    let rows: Vec<Row<'_>> = app
        .filtered_items
        .iter()
        .map(|item| {
            let (width, row) = build_table_row(app, &mcp_selection, item);
            max_name_width = max_name_width.max(width);
            row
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

fn build_table_row(
    app: &AppState,
    mcp_selection: &McpSelection,
    item: &ListItem,
) -> (usize, Row<'static>) {
    let change = |parent: &Option<String>, kind, id: &str| {
        parent
            .as_ref()
            .and_then(|name| app.item(ResourceKind::Preset, name))
            .and_then(|row| row.preset.as_ref())
            .map_or("", |data| data.change_label(kind, id))
    };
    match item {
        ListItem::Preset { name, .. } => preset_row(app, mcp_selection, item, name),
        ListItem::VirtualGroup { name } => (
            name.chars().count(),
            Row::new(vec![
                Cell::from(name.clone()).style(Style::default().fg(Color::Cyan)),
                Cell::from(""),
                Cell::from(""),
                Cell::from("Skills and MCP servers not covered by any preset")
                    .style(Style::default().fg(Color::DarkGray)),
            ]),
        ),
        ListItem::McpServer { id, preset } => mcp_server_row(
            app,
            mcp_selection,
            id,
            change(preset, ResourceKind::McpServer, id),
        ),
        ListItem::Skill { name, preset } => {
            skill_row(app, name, change(preset, ResourceKind::Skill, name))
        }
    }
}

fn preset_row(
    app: &AppState,
    mcp_selection: &McpSelection,
    item: &ListItem,
    name: &str,
) -> (usize, Row<'static>) {
    let row = &app.items[&ResourceKind::Preset][name];
    let (plain, line) = preset_name_cell(app, item, &row.label, !row.defined);
    let (enabled_char, enabled_color) = if row.selection.enabled {
        ("●", Color::Green)
    } else {
        ("○", Color::DarkGray)
    };

    let (status_text, status_style) = if row.registry_unavailable {
        (
            "Registry unavailable".into(),
            Style::default().fg(Color::Red),
        )
    } else if !row.defined {
        ("Missing".into(), Style::default().fg(Color::Red))
    } else if row.preset.as_ref().is_some_and(|p| p.changed()) {
        ("Changed".into(), Style::default().fg(Color::Yellow))
    } else {
        let counts = preset_counts(app, name, mcp_selection);
        (
            format!("{}/{}", counts.active, counts.total),
            Style::default(),
        )
    };
    let desc = row.description.as_deref().unwrap_or("").replace('\n', " ");
    (
        plain.chars().count(),
        Row::new(vec![
            Cell::from(line),
            Cell::from(enabled_char).style(Style::default().fg(enabled_color)),
            Cell::from(status_text).style(status_style),
            Cell::from(desc).style(Style::default().fg(Color::DarkGray)),
        ]),
    )
}

fn mcp_server_row(
    app: &AppState,
    mcp_selection: &McpSelection,
    id: &str,
    change: &str,
) -> (usize, Row<'static>) {
    let row = &app.items[&ResourceKind::McpServer][id];
    let server = app.project.registry().mcp_servers.get(id);
    let (plain, line) = member_name_cell(
        'M',
        Color::LightBlue,
        &format!("{}{change}", app.mcp_server_name(id)),
    );
    let (enabled_char, enabled_color) = if !row.editable {
        ("—", Color::DarkGray)
    } else if mcp_selection.enabled_servers.contains(id) {
        ("●", Color::Green)
    } else {
        ("○", Color::DarkGray)
    };
    let classified = McpServerStatus::classify(row, server.is_some());
    let (status_text, status_color) = match (classified, app.mcp_server_health(id)) {
        (McpServerStatus::EnabledInSync | McpServerStatus::Available, Some(health)) => {
            match health.availability() {
                Availability::Checking => ("Checking…", Color::Cyan),
                Availability::Available => ("Available", Color::Green),
                Availability::Unavailable => ("Unavailable", Color::Red),
            }
        }
        _ => classified.table_cell(),
    };
    let desc = row
        .description
        .as_deref()
        .map(|d| d.replace('\n', " "))
        .or_else(|| server.map(|s| s.connection.summary()))
        .unwrap_or_default();
    (
        plain.chars().count(),
        Row::new(vec![
            Cell::from(line),
            Cell::from(enabled_char).style(Style::default().fg(enabled_color)),
            Cell::from(status_text).style(Style::default().fg(status_color)),
            Cell::from(desc).style(Style::default().fg(Color::DarkGray)),
        ]),
    )
}

fn skill_row(app: &AppState, name: &str, change: &str) -> (usize, Row<'static>) {
    let skill = &app.project.state().skills[name];
    let row = &app.items[&ResourceKind::Skill][name];
    let (enabled_char, enabled_color) = if !row.editable {
        ("—", Color::DarkGray)
    } else if row.selection.enabled {
        ("●", Color::Green)
    } else {
        ("○", Color::DarkGray)
    };
    let (status_text, status_color) = match row.skill_status.as_ref().unwrap_or(&skill.status) {
        SkillStatus::EnabledNeedRepair(_) => ("NeedRepair", Color::Yellow),
        SkillStatus::EnabledOutdated => ("Outdated", Color::Yellow),
        SkillStatus::EnabledModified => ("Modified", Color::Yellow),
        SkillStatus::ConflictUnmanaged => ("Conflict", Color::Red),
        SkillStatus::MissingFromLibrary => ("Missing", Color::Red),
        SkillStatus::Stale { .. } => ("Stale", Color::Red),
        SkillStatus::DisabledOverride => ("Override", Color::DarkGray),
        SkillStatus::Unmanaged => ("Unmanaged", Color::Gray),
        SkillStatus::EnabledInSync | SkillStatus::LibraryOnly => ("", Color::DarkGray),
    };
    let desc = skill
        .catalog_entry
        .as_ref()
        .and_then(|i| i.description.as_deref())
        .unwrap_or("")
        .replace('\n', " ");
    let (plain, line) = member_name_cell('S', Color::Green, &format!("{name}{change}"));
    (
        plain.chars().count(),
        Row::new(vec![
            Cell::from(line),
            Cell::from(enabled_char).style(Style::default().fg(enabled_color)),
            Cell::from(status_text).style(Style::default().fg(status_color)),
            Cell::from(desc).style(Style::default().fg(Color::DarkGray)),
        ]),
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

pub(super) fn render_status_filter(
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
