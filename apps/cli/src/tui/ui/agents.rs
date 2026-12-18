//! Dedicated `Agents (Ctrl+)` pane with right-aligned Git tracking & `.gitignore` toggle.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use agent_env::project::git::GitAwareness;

use crate::tui::app::AppState;

pub(super) struct AgentChipLayout {
    lines: Vec<Line<'static>>,
    hit_rects: Vec<(usize, u16, u16, u16)>,
    gitignore_rect: (u16, u16, u16),
}

impl AgentChipLayout {
    pub(super) fn line_count(&self) -> usize {
        self.lines.len().max(1)
    }
}

fn spans_width(spans: &[Span<'_>]) -> u16 {
    spans
        .iter()
        .map(|span| u16::try_from(span.width()).unwrap_or(u16::MAX))
        .fold(0u16, u16::saturating_add)
}

fn gitignore_chip_spans(app: &AppState) -> Vec<Span<'static>> {
    let (dot, dot_style) = if app.project.manifest().gitignore {
        (
            "● ",
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        ("○ ", Style::default().fg(Color::DarkGray))
    };
    let (git_text, git_color) = match app.project.state().git_awareness {
        GitAwareness::NotARepo => ("No Git repo", Color::DarkGray),
        GitAwareness::NoManagedSkills => ("Git: no managed skills", Color::DarkGray),
        GitAwareness::Ignored => ("Git: Ignored", Color::Green),
        GitAwareness::Tracked => ("Git: Tracked", Color::Cyan),
        GitAwareness::UntrackedOrMixed { .. } => ("Git: Untracked/Mixed ⚠", Color::Yellow),
    };
    vec![
        Span::styled(dot, dot_style),
        Span::styled("g ", Style::default().fg(Color::Cyan)),
        Span::styled(git_text, Style::default().fg(git_color)),
    ]
}

pub(super) fn layout_agents_pane(app: &AppState, inner_width: u16) -> AgentChipLayout {
    const GAP: &str = "  ";
    const GAP_WIDTH: u16 = 2;

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut current_spans: Vec<Span<'static>> = Vec::new();
    let mut hit_rects: Vec<(usize, u16, u16, u16)> = Vec::new();
    let mut cursor_x: u16 = 0;
    let mut row_y: u16 = 0;

    if app.project.state().agents.is_empty() {
        let placeholder = Span::styled(
            "Canonical only (.agents/skills/)",
            Style::default().fg(Color::DarkGray),
        );
        cursor_x = u16::try_from(placeholder.width()).unwrap_or(u16::MAX);
        current_spans.push(placeholder);
    } else {
        for (idx, agent) in app.project.state().agents.iter().enumerate() {
            let (dot, dot_style, name_style) = if !agent.project_disabled {
                (
                    "● ",
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                    Style::default().add_modifier(Modifier::BOLD),
                )
            } else if agent.dir_actively_linked {
                (
                    "○ ",
                    Style::default().fg(Color::Yellow),
                    Style::default().fg(Color::DarkGray),
                )
            } else {
                (
                    "○ ",
                    Style::default().fg(Color::DarkGray),
                    Style::default().fg(Color::DarkGray),
                )
            };

            let mut chip_spans = vec![Span::styled(dot, dot_style)];
            if idx < 9 {
                chip_spans.push(Span::styled(
                    format!("{} ", idx + 1),
                    Style::default().fg(Color::Cyan),
                ));
            }
            chip_spans.push(Span::styled(agent.display_name.clone(), name_style));

            let chip_width = spans_width(&chip_spans);

            if !current_spans.is_empty()
                && inner_width > 0
                && cursor_x
                    .saturating_add(GAP_WIDTH)
                    .saturating_add(chip_width)
                    > inner_width
            {
                lines.push(Line::from(std::mem::take(&mut current_spans)));
                row_y = row_y.saturating_add(1);
                cursor_x = 0;
            } else if !current_spans.is_empty() {
                current_spans.push(Span::raw(GAP));
                cursor_x = cursor_x.saturating_add(GAP_WIDTH);
            }

            hit_rects.push((idx, cursor_x, row_y, chip_width));
            current_spans.extend(chip_spans);
            cursor_x = cursor_x.saturating_add(chip_width);
        }
    }

    let gitignore_spans = gitignore_chip_spans(app);
    let gitignore_width = spans_width(&gitignore_spans);
    let gitignore_rect = if !current_spans.is_empty()
        && cursor_x
            .saturating_add(GAP_WIDTH)
            .saturating_add(gitignore_width)
            <= inner_width
    {
        let pad = inner_width - cursor_x - gitignore_width;
        current_spans.push(Span::raw(" ".repeat(usize::from(pad))));
        let rel_x = inner_width - gitignore_width;
        current_spans.extend(gitignore_spans);
        lines.push(Line::from(current_spans));
        (rel_x, row_y, gitignore_width)
    } else {
        if !current_spans.is_empty() {
            lines.push(Line::from(current_spans));
            row_y = row_y.saturating_add(1);
        }
        let rel_x = inner_width.saturating_sub(gitignore_width);
        let mut right_line = Vec::with_capacity(gitignore_spans.len() + 1);
        if rel_x > 0 {
            right_line.push(Span::raw(" ".repeat(usize::from(rel_x))));
        }
        right_line.extend(gitignore_spans);
        lines.push(Line::from(right_line));
        (rel_x, row_y, gitignore_width)
    };

    AgentChipLayout {
        lines,
        hit_rects,
        gitignore_rect,
    }
}

fn rel_rect_in_inner(inner: Rect, rel_x: u16, rel_y: u16, width: u16) -> Option<Rect> {
    if rel_y >= inner.height || rel_x >= inner.width {
        return None;
    }
    let rect = Rect::new(
        inner.x.saturating_add(rel_x),
        inner.y.saturating_add(rel_y),
        width.min(inner.width.saturating_sub(rel_x)),
        1,
    );
    (!rect.is_empty()).then_some(rect)
}

pub(super) fn render_agents_pane(
    frame: &mut Frame<'_>,
    layout: AgentChipLayout,
    block: Block<'_>,
    area: Rect,
) -> (Vec<(usize, Rect)>, Rect) {
    let inner = block.inner(area);
    frame.render_widget(Paragraph::new(layout.lines).block(block), area);
    if inner.is_empty() {
        return (Vec::new(), Rect::default());
    }
    let agent_toggles = layout
        .hit_rects
        .into_iter()
        .filter_map(|(idx, rel_x, rel_y, width)| {
            rel_rect_in_inner(inner, rel_x, rel_y, width).map(|rect| (idx, rect))
        })
        .collect();
    let (gx, gy, gw) = layout.gitignore_rect;
    let gitignore_toggle = rel_rect_in_inner(inner, gx, gy, gw).unwrap_or_default();
    (agent_toggles, gitignore_toggle)
}
