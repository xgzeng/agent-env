//! Centered confirmation, hard-error, partial-apply, and help modal dialogs.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};

use agent_env::blocker::{ConfirmableBlocker, HardBlocker};
use agent_env::project::{ExecutionSummary, PlannedMutation};

use crate::tui::app::AppState;

pub(super) fn render_confirm_modal(
    frame: &mut Frame<'_>,
    app: &AppState,
    plan: &PlannedMutation,
    blockers: &[ConfirmableBlocker],
    revised: bool,
    scroll: u16,
) {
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
                    "• {} MCP server '{}' for {}",
                    action.kind,
                    app.mcp_server_name(&action.server),
                    file.agent,
                )));
            }
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        if plan.creates_manifest() {
            "[y] Initialize and apply    [n / Esc] Cancel"
        } else {
            "[y / Enter] Apply    [n / Esc] Cancel"
        },
        Style::default().fg(Color::Yellow),
    )));
    let title = if plan.creates_manifest() {
        " Initialize Project? "
    } else if plan
        .mcp
        .as_ref()
        .is_some_and(agent_env::project::mcp::plan::Plan::has_changes)
    {
        " Review Pending Actions "
    } else {
        " Confirm Destructive/Overwriting Action "
    };
    render_scrollable_modal(frame, title, Color::Yellow, (76, 60), lines, scroll);
}

pub(super) fn render_hard_error_modal(
    frame: &mut Frame<'_>,
    app: &AppState,
    title: &str,
    blockers: &[HardBlocker],
) {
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
    render_scrollable_modal(frame, &format!(" {title} "), Color::Red, (76, 55), lines, 0);
}

pub(super) fn render_partial_modal(
    frame: &mut Frame<'_>,
    app: &AppState,
    summary: &ExecutionSummary,
    pending: &[String],
    error: &str,
    scroll: u16,
) {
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
    lines.push(Line::from("[↑ / ↓] Scroll    [Enter / Esc] Dismiss"));
    render_scrollable_modal(
        frame,
        " Apply Interrupted ",
        Color::Yellow,
        (76, 60),
        lines,
        scroll,
    );
}

pub(super) fn render_help_modal(frame: &mut Frame<'_>) {
    let help_lines = vec![
        Line::from("Navigation: j/k or ↑/↓ · g/G top/bottom · Enter open preview · Esc back"),
        Line::from("Mouse: click rows, preset arrows, agents, or .gitignore · wheel to scroll"),
        Line::from(
            "Preview: j/k or ↑/↓ scroll · J/K or PgUp/PgDn page · g top · Esc return to list",
        ),
        Line::from("Filter: / or click to type · Enter keep · Esc clear"),
        Line::from("Status: t or click to open · ↑/↓ select · Enter apply · Esc close"),
        Line::from("Project: ←/→ fold/unfold preset · Space toggle · r repair selected item"),
        Line::from("MCP: c check selected or enabled MCP server(s)"),
        Line::from("Agents: Ctrl+1..9 or click in Agents pane to enable/disable"),
        Line::from("Git: Ctrl+g or click Git status in Agents pane to toggle .gitignore"),
        Line::from("Refresh: R reread the catalog and project"),
        Line::from("General: ? help · q / Ctrl+C quit"),
    ];
    render_scrollable_modal(frame, " Keybindings ", Color::Cyan, (70, 65), help_lines, 0);
}

fn render_scrollable_modal(
    frame: &mut Frame<'_>,
    title: &str,
    border_color: Color,
    percent: (u16, u16),
    lines: Vec<Line<'_>>,
    scroll: u16,
) {
    let area = centered_rect(percent.0, percent.1, frame.area());
    frame.render_widget(Clear, area);
    let modal = Paragraph::new(lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(title)
                .border_style(Style::default().fg(border_color)),
        )
        .wrap(Wrap { trim: false });
    let max_scroll = modal
        .line_count(area.width.saturating_sub(2))
        .saturating_sub(usize::from(area.height.saturating_sub(2)));
    let max_scroll = u16::try_from(max_scroll).unwrap_or(u16::MAX);
    frame.render_widget(modal.scroll((scroll.min(max_scroll), 0)), area);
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
