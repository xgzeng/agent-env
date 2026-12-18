//! Full-screen item preview view (`Enter` from list, `Esc` to return).

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

use agent_env::mcp::health::Availability;
use agent_env::project::items::ItemKind;
use agent_env::registry::Connection;

use crate::tui::app::{AppState, ListItem};

use super::status::{McpServerStatus, mcp_server_preset_names};

pub(super) fn render_preview_view(frame: &mut Frame<'_>, app: &AppState, area: Rect) -> u16 {
    let mut lines: Vec<Line<'_>> = Vec::new();
    match app.selected_item() {
        Some(ListItem::Preset { name, .. }) => append_preset_preview(app, name, &mut lines),
        Some(ListItem::McpServer { id, .. }) => append_mcp_server_preview(app, id, &mut lines),
        Some(ListItem::Skill { name, .. }) => append_skill_preview(app, name, &mut lines),
        Some(ListItem::VirtualGroup { .. }) => {}
        None => lines.push(Line::from("No items match the current search/filters.")),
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

fn append_preset_preview(app: &AppState, name: &str, lines: &mut Vec<Line<'_>>) {
    let row = &app.items[&ItemKind::Preset][name];
    lines.push(Line::from(Span::styled(
        format!("Preset: {}", row.label),
        Style::default().add_modifier(Modifier::BOLD),
    )));
    if row.registry_unavailable {
        lines.push(Line::from(Span::styled(
            "Status: Registry unavailable",
            Style::default().fg(Color::Red),
        )));
    } else if !row.defined {
        lines.push(Line::from(Span::styled(
            "Status: Missing Preset (absent from local registry)",
            Style::default().fg(Color::Red),
        )));
    } else {
        if let Some(desc) = &row.description {
            lines.push(Line::from(format!("Description: {desc}")));
        }
        lines.push(Line::from(format!(
            "Enabled in project: {}",
            row.selection.enabled
        )));
        if let Some(preset) = &row.preset {
            lines.push(Line::from(""));
            lines.push(Line::from("Member skills (S):"));
            if preset.skills.is_empty() {
                lines.push(Line::from("  (none)"));
            }
            for member in &preset.skills {
                let st = app
                    .project
                    .state()
                    .skills
                    .get(member)
                    .map_or("Missing from Library", |s| s.status.label());
                lines.push(Line::from(format!("  - S {member}: {st}")));
            }
            lines.push(Line::from(""));
            append_mcp_preset_members(app, &preset.mcps, lines);
        }
    }
}

fn append_mcp_preset_members(
    app: &AppState,
    members: &std::collections::BTreeSet<String>,
    lines: &mut Vec<Line<'_>>,
) {
    lines.push(Line::from("Member servers (M):"));
    if members.is_empty() {
        lines.push(Line::from("  (none)"));
        return;
    }
    for member in members {
        let member_row = &app.items[&ItemKind::McpServer][member];
        let defined = app.project.registry().mcp_servers.contains_key(member);
        let st = McpServerStatus::classify(member_row, defined).preview_label();
        let health_suffix = match app.mcp_server_health(member).map(|h| h.availability()) {
            Some(Availability::Checking) => " [Checking…]",
            Some(Availability::Available) => " [Available]",
            Some(Availability::Unavailable) => " [Unavailable]",
            None => "",
        };
        lines.push(Line::from(format!(
            "  - M {}: {st}{health_suffix}",
            app.mcp_server_name(member)
        )));
    }
}

fn append_mcp_server_preview(app: &AppState, id: &str, lines: &mut Vec<Line<'_>>) {
    let row = &app.items[&ItemKind::McpServer][id];
    let server = app.project.registry().mcp_servers.get(id);
    lines.push(Line::from(Span::styled(
        format!("M {}", app.mcp_server_name(id)),
        Style::default().add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(format!(
        "Status: {}",
        McpServerStatus::classify(row, server.is_some()).preview_label()
    )));
    if server.is_some() {
        let (avail_text, avail_color) = match app.mcp_server_health(id) {
            Some(health) => match health.availability() {
                Availability::Checking => ("Checking…".to_owned(), Color::Cyan),
                Availability::Available => (
                    format!("Available — {}", health.summary_line()),
                    Color::Green,
                ),
                Availability::Unavailable => (
                    format!("Unavailable — {}", health.summary_line()),
                    Color::Red,
                ),
            },
            None => ("Not checked (press c to check)".to_owned(), Color::DarkGray),
        };
        lines.push(Line::from(vec![
            Span::raw("Availability: "),
            Span::styled(avail_text, Style::default().fg(avail_color)),
        ]));
    }
    if let Some(server) = server {
        if let Some(desc) = &server.description {
            lines.push(Line::from(format!("Description: {desc}")));
        }
        match &server.connection {
            Connection::Stdio { env, .. } => {
                lines.push(Line::from("Transport: stdio"));
                lines.push(Line::from(format!(
                    "Command: {}",
                    server.connection.summary()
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
    let entry_key = app.project.registry().server_key(id);
    for file in app.project.mcp_plan().iter().flat_map(|plan| &plan.files) {
        if let Some(status) = file.statuses.get(entry_key) {
            any_target = true;
            lines.push(Line::from(format!(
                "  - {}: {}",
                file.agent,
                status.label()
            )));
        }
        for action in file
            .actions
            .iter()
            .filter(|action| action.server == entry_key)
        {
            any_target = true;
            lines.push(Line::from(format!("  - {}: {}", file.agent, action.kind)));
        }
    }
    if !any_target && row.selection.enabled {
        lines.push(Line::from(
            "No eligible active MCP target agents in this project.",
        ));
    }
}

fn append_skill_preview(app: &AppState, name: &str, lines: &mut Vec<Line<'_>>) {
    let skill = &app.project.state().skills[name];
    lines.push(Line::from(Span::styled(
        format!("S {name}"),
        Style::default().add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(format!("Status: {}", skill.status.label())));
    if let Some(cat) = &skill.catalog_entry {
        if let Some(src_type) = &cat.source_type {
            lines.push(Line::from(format!("Source: {src_type}")));
        }
        lines.push(Line::from(format!("Central path: {}", cat.path.display())));
        let presets = app.skill_preset_names(name);
        if !presets.is_empty() {
            lines.push(Line::from(format!("Presets: {}", presets.join(", "))));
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
        app.project
            .root()
            .join(".agents/skills")
            .join(name)
            .display()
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
