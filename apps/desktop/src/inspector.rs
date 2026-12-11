//! On-demand details for the current project and Library selection.
use agent_env::library::{Kind, TargetStatus};
use agent_env::mcp::registry::Connection;
use nsh_base::theme;
use nsh_core::prelude::*;

use super::{Project, Ui, folder_name, mcp_inspector, ui};

#[derive(Clone)]
pub(super) enum Detail {
    Item(Kind, String),
    PresetPair(String, String),
}

pub(super) fn page(ui: &Ui, p: &Project, detail: &Detail) -> impl IntoElement + use<> {
    let back = ui.clone();
    let current = match detail {
        Detail::PresetPair(name, _) => name.clone(),
        Detail::Item(kind, id) => {
            if matches!(kind, Kind::McpServer | Kind::McpPreset) {
                p.mcp_label(*kind, id).to_owned()
            } else {
                p.library()
                    .get(kind)
                    .and_then(|group| group.get(id))
                    .map(|row| row.label.clone())
                    .unwrap_or_else(|| id.clone())
            }
        }
    };
    let mut body = view().gap_2().p_5().child(ui::breadcrumb_subpage(
        ui,
        "Projects",
        folder_name(&p.root),
        "Back to project",
        move || back.edit(|w| w.detail = None),
        current,
    ));
    let heading = |name: &str| {
        text(name.to_owned())
            .text_size(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
    };
    match detail {
        Detail::PresetPair(name, mcp_id) => {
            body = body.child(heading(name));
            let rows = p.library();
            for (kind, child, id) in [
                (Kind::SkillPreset, Kind::Skill, name),
                (Kind::McpPreset, Kind::McpServer, mcp_id),
            ] {
                let Some(row) = rows
                    .get(&kind)
                    .and_then(|group| group.get(id))
                    .filter(|row| row.defined)
                else {
                    body = body.child(text(format!("{} unavailable", kind.label())));
                    continue;
                };
                let selection = if row.draft.enabled { "Enabled" } else { "Off" };
                body = body
                    .child(
                        text(format!("{} · {selection}", kind.label()))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        row.description
                            .as_ref()
                            .map(|description| text(description.clone())),
                    )
                    .child(text(row.status(kind, &rows)));
                if row.members.is_empty() {
                    body = body.child(text("No members"));
                }
                for member in &row.members {
                    let label = if child == Kind::McpServer {
                        p.mcp_label(child, member)
                    } else {
                        member
                    };
                    body = body.child(text(label.to_owned()));
                }
            }
        }
        Detail::Item(kind, id) => {
            let rows = p.library();
            if let Some(row) = rows.get(kind).and_then(|group| group.get(id)) {
                body = body
                    .child(heading(
                        if matches!(kind, Kind::McpServer | Kind::McpPreset) {
                            p.mcp_label(*kind, id)
                        } else {
                            &row.label
                        },
                    ))
                    .child(text(kind.label()).text_color(|| theme().muted_foreground))
                    .child(
                        row.description
                            .as_ref()
                            .map(|description| text(description.clone())),
                    )
                    .child(text(row.status(*kind, &rows)));
                if row.draft.disabled {
                    body = body.child(text("Disabled by project override"));
                }
                if row.draft.direct {
                    body = body.child(text("Selected directly"));
                }
                let parents: Vec<_> = rows
                    .iter()
                    .filter(|(parent, _)| parent.member_kind() == Some(*kind))
                    .flat_map(|(parent, group)| {
                        group.iter().map(move |(key, row)| (*parent, key, row))
                    })
                    .filter(|(_, _, r)| r.draft.enabled && r.members.contains(id))
                    .map(|(parent, key, row)| {
                        if parent == Kind::McpPreset {
                            p.mcp_label(parent, key)
                        } else {
                            row.label.as_str()
                        }
                    })
                    .collect();
                if !parents.is_empty() {
                    body = body.child(text(format!(
                        "Selected presets containing this item · {}",
                        parents.join(", ")
                    )));
                }
                if !row.draft.enabled && !row.draft.disabled {
                    body = body.child(text("Unselected in this project"));
                }
                if kind.member_kind().is_some() && row.defined {
                    body = body.child(text(if row.members.is_empty() {
                        "No members".into()
                    } else {
                        format!(
                            "Members · {}",
                            row.members
                                .iter()
                                .map(|id| {
                                    if *kind == Kind::McpPreset {
                                        p.mcp_label(Kind::McpServer, id)
                                    } else {
                                        id.as_str()
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }));
                }
                if *kind == Kind::McpServer {
                    if let Some(server) = p.registry().and_then(|r| r.servers.get(id)) {
                        let inspect_ui = ui.clone();
                        let inspect_root = p.root.clone();
                        let inspect_id = id.clone();
                        let inspect_name = p.mcp_label(*kind, id).to_owned();
                        let inspect_server = server.clone();
                        body = body
                            .child(text(match server.connection {
                                Connection::Stdio { .. } => "Transport · stdio",
                                Connection::Http { .. } => "Transport · Streamable HTTP",
                            }))
                            .child(
                                view().items_start().child(
                                    nsh_base::button()
                                        .app_class(ui::PRESSABLE)
                                        .h(px(34.0))
                                        .px(px(14.0))
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .rounded_md()
                                        .border_1()
                                        .border_color(ui::WORKSPACE_BORDER)
                                        .bg(ui::LIBRARY_SURFACE)
                                        .text_color(ui::STDIO_FOREGROUND)
                                        .on_press(move || {
                                            mcp_inspector::open(
                                                &inspect_ui,
                                                mcp_inspector::Origin::Project {
                                                    root: inspect_root.clone(),
                                                    server_id: inspect_id.clone(),
                                                },
                                                inspect_id.clone(),
                                                inspect_name.clone(),
                                                inspect_server.clone(),
                                            );
                                        })
                                        .child(ui::inspect_icon(14.0))
                                        .child(
                                            text("Inspect server")
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD),
                                        ),
                                ),
                            );
                    }
                    for (agent_key, status) in &row.targets {
                        let file = p
                            .saved_mcp()
                            .and_then(|plan| plan.files.iter().find(|f| f.agent == *agent_key));
                        let name = agent_env::agent::find(agent_key)
                            .map(agent_env::agent::AgentAdapter::display_name)
                            .unwrap_or(agent_key);
                        let reason = file
                            .and_then(|f| f.statuses.get(id))
                            .map(|s| s.label())
                            .unwrap_or(match status {
                                TargetStatus::Deployed => "Deployed",
                                TargetStatus::Conflict => "Conflict",
                                TargetStatus::NeedsRepair => "Needs repair",
                                TargetStatus::Unknown => "Status unknown",
                                TargetStatus::Unsupported => "Unsupported mapping",
                            });
                        body = body.child(text(format!("{name} · {reason}")));
                        if let Some(file) = file {
                            for action in file.actions.iter().filter(|a| &a.server == id) {
                                body = body.child(text(format!("{name} · {}", action.kind)));
                            }
                        }
                    }
                }
                if *kind == Kind::Skill
                    && let Some(skill) = p.plan.initial_state.skills.get(id)
                {
                    body = body.child(text(skill.status.label()));
                    for (label, links) in [
                        ("Missing links", &skill.missing_links),
                        ("Foreign links", &skill.foreign_links),
                        ("Obsolete links", &skill.obsolete_links),
                    ] {
                        if !links.is_empty() {
                            body = body.child(text(format!("{label} · {}", links.join(", "))));
                        }
                    }
                    let local = p.root.join(".agents/skills").join(id);
                    let path = if local.join("SKILL.md").is_file() {
                        Some(local.as_path())
                    } else {
                        skill.catalog_entry.as_ref().map(|s| s.path.as_path())
                    };
                    if let Some(path) = path {
                        let doc = agent_env::hash::parse_skill_md(path);
                        body = body.child(
                            text(path.display().to_string())
                                .text_color(|| theme().muted_foreground),
                        );
                        if doc.exists {
                            for (field, value) in doc.frontmatter {
                                body = body.child(text(format!("{field} · {value}")));
                            }
                            body = body.child(ui::markdown_view(doc.body));
                        } else {
                            body = body.child(text("SKILL.md unavailable"));
                        }
                    }
                }
            } else {
                body = body
                    .child(heading(
                        if matches!(kind, Kind::McpServer | Kind::McpPreset) {
                            p.mcp_label(*kind, id)
                        } else {
                            id
                        },
                    ))
                    .child(text("Item is no longer in the Library."));
            }
        }
    }
    scroll().flex_1().child(body)
}
