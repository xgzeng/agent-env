//! `ratatui` rendering for the project table, previews, status/agents panes, and overlays.

mod agents;
mod list;
mod modals;
mod preview;
mod status;

use ratatui::Frame;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Margin, Position, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, TableState};

use crate::tui::app::{AppState, ModalState, ViewMode};

/// Draws the complete TUI frame onto `frame`.
pub fn draw(frame: &mut Frame<'_>, app: &AppState) {
    draw_with_mouse_targets(frame, app);
}

#[derive(Default)]
pub(super) struct MouseTargets {
    pub(super) gitignore_toggle: Rect,
    pub(super) agent_toggles: Vec<(usize, Rect)>,
    pub(super) main: Rect,
    pub(super) rows: TableRows,
    pub(super) search_input: Rect,
    pub(super) status_filter_button: Rect,
    pub(super) status_filter_options: TableRows,
    pub(super) preview_max_scroll: u16,
}

impl MouseTargets {
    pub(super) fn agent_at(&self, position: Position) -> Option<usize> {
        self.agent_toggles
            .iter()
            .find_map(|&(index, rect)| rect.contains(position).then_some(index))
    }
}

#[derive(Default)]
pub(super) struct TableRows {
    pub(super) area: Rect,
    pub(super) offset: usize,
}

impl TableRows {
    pub(super) fn new(table: Rect, state: &TableState) -> Self {
        let mut area = table.inner(Margin::new(1, 1));
        // ProjectItems begin below the one-line column header.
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
    const MIN_MAIN_HEIGHT: u16 = 8;
    const FOOTER_HEIGHT: u16 = 2;

    let area = frame.area();
    let status_widget = status::status_paragraph(app);
    let mut status_frame = Block::bordered()
        .title(" Status ")
        .border_style(Style::default().fg(Color::DarkGray));
    let status_inner = status_frame.inner(area);
    let border_height = area.height.saturating_sub(status_inner.height);
    let status_content_height = status_widget.line_count(status_inner.width);

    let mut agents_frame = Block::bordered()
        .title(" Agents (Ctrl+) ")
        .border_style(Style::default().fg(Color::DarkGray));
    let agents_inner = agents_frame.inner(area);
    let agents_layout = agents::layout_agents_pane(app, agents_inner.width);
    let agents_content_height = agents_layout.line_count();
    let min_pane_height = border_height + 1;
    let max_agents_height = area
        .height
        .saturating_sub(MIN_MAIN_HEIGHT + min_pane_height + FOOTER_HEIGHT)
        .max(min_pane_height);
    let agents_height = (agents_content_height + usize::from(border_height))
        .min(usize::from(max_agents_height)) as u16;
    if agents_content_height > usize::from(agents_height.saturating_sub(border_height)) {
        agents_frame = agents_frame.title_bottom(" … ");
    }

    let max_status_height = area
        .height
        .saturating_sub(MIN_MAIN_HEIGHT + agents_height + FOOTER_HEIGHT)
        .max(min_pane_height);
    let status_height = (status_content_height.max(1) + usize::from(border_height))
        .min(usize::from(max_status_height)) as u16;
    if status_content_height > usize::from(status_height.saturating_sub(border_height)) {
        status_frame = status_frame.title_bottom(" … ");
    }

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Fill(1),
            Constraint::Length(status_height),
            Constraint::Length(agents_height),
            Constraint::Length(FOOTER_HEIGHT),
        ])
        .split(area);

    let mut targets = MouseTargets {
        main: outer[0],
        ..MouseTargets::default()
    };
    match app.view_mode {
        ViewMode::List => {
            (
                targets.rows,
                targets.search_input,
                targets.status_filter_button,
            ) = list::render_list_view(frame, app, targets.main);
        }
        ViewMode::Preview => {
            targets.preview_max_scroll = preview::render_preview_view(frame, app, targets.main);
        }
    }

    frame.render_widget(status_widget.block(status_frame), outer[1]);
    (targets.agent_toggles, targets.gitignore_toggle) =
        agents::render_agents_pane(frame, agents_layout, agents_frame, outer[2]);
    render_footer(frame, app, outer[3]);

    match &app.modal {
        ModalState::None => {}
        ModalState::StatusFilter { highlighted } => {
            targets.status_filter_options = list::render_status_filter(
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
        } => {
            modals::render_confirm_modal(frame, app, plan, blockers, *revised, app.preview_scroll);
        }
        ModalState::HardError { title, blockers } => {
            modals::render_hard_error_modal(frame, app, title, blockers);
        }
        ModalState::Partial {
            summary,
            pending,
            error,
        } => {
            modals::render_partial_modal(frame, app, summary, pending, error, app.preview_scroll);
        }
        ModalState::Help => {
            modals::render_help_modal(frame);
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

fn render_footer(frame: &mut Frame<'_>, app: &AppState, area: Rect) {
    let hints = match app.view_mode {
        ViewMode::List
            if app
                .selected_item()
                .is_some_and(|item| app.preset_is_folded(item).is_some()) =>
        {
            "j/k: move · ←/→: fold/unfold · Enter: preview · Space: toggle · r: repair · c: check MCP · /: search · t: status · Ctrl+1-9: agents · ?: help"
        }
        ViewMode::List => {
            "j/k: move · Enter: preview · Space: toggle · r: repair · c: check MCP · /: search · t: status · Ctrl+1-9: agents · ?: help"
        }
        ViewMode::Preview => {
            "j/k: scroll · J/K: page · g: top · Space: toggle · r: repair · c: check MCP · Ctrl+1-9: agents · Esc: back · ?: help"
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
