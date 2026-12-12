//! Full-screen item preview view (`Enter` from list, `Esc` to return).

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

use agent_env::library::Kind;
use agent_env::mcp::registry::Connection;

use crate::tui::app::{AppState, ListItem};

use super::status::{McpServerStatus, mcp_server_preset_names};

pub(super) fn render_preview_view(frame: &mut Frame<'_>, app: &AppState, area: Rect) -> u16 {
    let mut lines: Vec<Line<'_>> = Vec::new();
    match app.selected_item() {
        Some(ListItem::Preset {
            name,
            missing,
            mcp_id,
        }) => append_preset_preview(app, name, *missing, mcp_id.as_deref(), &mut lines),
        Some(ListItem::McpPreset { id }) => append_mcp_preset_preview(app, id, &mut lines),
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

fn append_preset_preview(
    app: &AppState,
    name: &str,
    missing: bool,
    mcp_id: Option<&str>,
    lines: &mut Vec<Line<'_>>,
) {
    lines.push(Line::from(Span::styled(
        if mcp_id.is_some() {
            format!("Preset (S + M): {name}")
        } else {
            format!("Preset (S): {name}")
        },
        Style::default().add_modifier(Modifier::BOLD),
    )));
    if missing {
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
            for member in members {
                let st = app
                    .state
                    .skills
                    .get(member)
                    .map_or("Unknown", |s| s.status.label());
                lines.push(Line::from(format!("  - S {member}: {st}")));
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
        append_mcp_preset_members(app, &mcp_preset.members, lines);
    }
}

fn append_mcp_preset_preview(app: &AppState, id: &str, lines: &mut Vec<Line<'_>>) {
    let row = &app.library[&Kind::McpPreset][id];
    lines.push(Line::from(Span::styled(
        format!("Preset (M): {}", app.mcp_preset_name(id)),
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
        append_mcp_preset_members(app, &preset.members, lines);
    } else {
        lines.push(Line::from(Span::styled(
            "Status: Missing Preset (absent from local MCP registry)",
            Style::default().fg(Color::Red),
        )));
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
        let member_row = &app.library[&Kind::McpServer][member];
        let defined = app.mcp_registry.servers.contains_key(member);
        let st = McpServerStatus::classify(member_row, defined).preview_label();
        lines.push(Line::from(format!(
            "  - M {}: {st}",
            app.mcp_server_name(member)
        )));
    }
}

fn append_mcp_server_preview(app: &AppState, id: &str, lines: &mut Vec<Line<'_>>) {
    let row = &app.library[&Kind::McpServer][id];
    let server = app.mcp_registry.servers.get(id);
    lines.push(Line::from(Span::styled(
        format!("M {}", app.mcp_server_name(id)),
        Style::default().add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(format!(
        "Status: {}",
        McpServerStatus::classify(row, server.is_some()).preview_label()
    )));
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
    for file in app.mcp_plan.iter().flat_map(|plan| &plan.files) {
        if let Some(status) = file.statuses.get(id) {
            any_target = true;
            lines.push(Line::from(format!(
                "  - {}: {}",
                file.agent,
                status.label()
            )));
        }
        for action in file.actions.iter().filter(|action| action.server == id) {
            any_target = true;
            lines.push(Line::from(format!("  - {}: {}", file.agent, action.kind)));
        }
    }
    if !any_target && row.draft.enabled {
        lines.push(Line::from(
            "No eligible active MCP target agents in this project.",
        ));
    }
}

fn append_skill_preview(app: &AppState, name: &str, lines: &mut Vec<Line<'_>>) {
    let skill = &app.state.skills[name];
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
