//! On-demand details for the current project and Library selection.

use agent_env::library::{Kind, Row, Rows};
use agent_env::mcp::registry::Connection;
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::{Project, Ui, folder_name, mcp_inspector, ui};

#[derive(Clone)]
pub(crate) enum Detail {
    Item(Kind, String),
    PresetPair(String, String),
}

fn heading(name: &str) -> impl IntoElement + use<> {
    text(name.to_owned())
        .text_size(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
}

fn item_label<'a>(p: &'a Project, rows: &'a Rows, kind: Kind, id: &'a str) -> &'a str {
    if matches!(kind, Kind::McpServer | Kind::McpPreset) {
        p.mcp_label(kind, id)
    } else {
        rows.get(&kind)
            .and_then(|group| group.get(id))
            .map_or(id, |row| row.label.as_str())
    }
}

fn preset_pair_view(
    p: &Project,
    rows: &Rows,
    name: &str,
    mcp_id: &str,
) -> impl IntoElement + use<> {
    let mut section = view().gap_2().child(heading(name));
    for (kind, child, id) in [
        (Kind::SkillPreset, Kind::Skill, name),
        (Kind::McpPreset, Kind::McpServer, mcp_id),
    ] {
        let Some(row) = rows
            .get(&kind)
            .and_then(|group| group.get(id))
            .filter(|row| row.defined)
        else {
            section = section.child(text(format!("{} unavailable", kind.label())));
            continue;
        };
        let selection = if row.draft.enabled { "Enabled" } else { "Off" };
        section = section
            .child(
                text(format!("{} · {selection}", kind.label())).font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                row.description
                    .as_ref()
                    .map(|description| text(description.clone())),
            )
            .child(text(row.status(kind, rows)));
        if row.members.is_empty() {
            section = section.child(text("No members"));
        }
        for member in &row.members {
            let label = if child == Kind::McpServer {
                p.mcp_label(child, member)
            } else {
                member
            };
            section = section.child(text(label.to_owned()));
        }
    }
    section
}

fn mcp_server_section(ui: &Ui, p: &Project, id: &str, row: &Row) -> impl IntoElement + use<> {
    let mut section = view().gap_2();
    if let Some(server) = p.registry().and_then(|r| r.servers.get(id)) {
        let inspect_ui = ui.clone();
        let inspect_root = p.root.clone();
        let inspect_name = p.mcp_label(Kind::McpServer, id).to_owned();
        let inspect_server = server.clone();
        section = section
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
                                },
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
        let name = agent_env::agent::display_name(agent_key);
        let reason = file
            .and_then(|f| f.statuses.get(id))
            .map(|s| s.label())
            .unwrap_or_else(|| status.label());
        section = section.child(text(format!("{name} · {reason}")));
        if let Some(file) = file {
            for action in file.actions.iter().filter(|a| a.server == id) {
                section = section.child(text(format!("{name} · {}", action.kind)));
            }
        }
    }
    section
}

fn skill_section(p: &Project, id: &str) -> impl IntoElement + use<> {
    let mut section = view().gap_2();
    let Some(skill) = p.plan.initial_state.skills.get(id) else {
        return section;
    };
    section = section.child(text(skill.status.label()));
    for (label, links) in [
        ("Missing links", &skill.missing_links),
        ("Foreign links", &skill.foreign_links),
        ("Obsolete links", &skill.obsolete_links),
    ] {
        if !links.is_empty() {
            section = section.child(text(format!("{label} · {}", links.join(", "))));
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
        section =
            section.child(text(path.display().to_string()).text_color(|| theme().muted_foreground));
        if doc.exists {
            for (field, value) in doc.frontmatter {
                section = section.child(text(format!("{field} · {value}")));
            }
            section = section.child(ui::markdown_view(doc.body));
        } else {
            section = section.child(text("SKILL.md unavailable"));
        }
    }
    section
}

fn item_view(ui: &Ui, p: &Project, rows: &Rows, kind: Kind, id: &str) -> impl IntoElement + use<> {
    let Some(row) = rows.get(&kind).and_then(|group| group.get(id)) else {
        return view()
            .gap_2()
            .child(heading(item_label(p, rows, kind, id)))
            .child(text("Item is no longer in the Library."));
    };

    let mut section = view()
        .gap_2()
        .child(heading(item_label(p, rows, kind, id)))
        .child(text(kind.label()).text_color(|| theme().muted_foreground))
        .child(
            row.description
                .as_ref()
                .map(|description| text(description.clone())),
        )
        .child(text(row.status(kind, rows)));

    if row.draft.disabled {
        section = section.child(text("Disabled by project override"));
    }
    if row.draft.direct {
        section = section.child(text("Selected directly"));
    }

    let parents: Vec<_> = rows
        .iter()
        .filter(|(parent, _)| parent.member_kind() == Some(kind))
        .flat_map(|(parent, group)| group.iter().map(move |(key, row)| (*parent, key, row)))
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
        section = section.child(text(format!(
            "Selected presets containing this item · {}",
            parents.join(", ")
        )));
    }
    if !row.draft.enabled && !row.draft.disabled {
        section = section.child(text("Unselected in this project"));
    }
    if kind.member_kind().is_some() && row.defined {
        section = section.child(text(if row.members.is_empty() {
            "No members".into()
        } else {
            format!(
                "Members · {}",
                row.members
                    .iter()
                    .map(|member_id| {
                        if kind == Kind::McpPreset {
                            p.mcp_label(Kind::McpServer, member_id)
                        } else {
                            member_id.as_str()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }));
    }
    if kind == Kind::McpServer {
        section = section.child(mcp_server_section(ui, p, id, row));
    }
    if kind == Kind::Skill {
        section = section.child(skill_section(p, id));
    }
    section
}

pub(crate) fn page(ui: &Ui, p: &Project, detail: &Detail) -> impl IntoElement + use<> {
    let rows = p.library();
    let back = ui.clone();
    let current = match detail {
        Detail::PresetPair(name, _) => name.clone(),
        Detail::Item(kind, id) => item_label(p, &rows, *kind, id).to_owned(),
    };
    let mut body = view().gap_2().p_5().child(ui::breadcrumb_subpage(
        ui,
        "Projects",
        folder_name(&p.root),
        "Back to project",
        move || back.edit(|w| w.set_detail(None)),
        current,
    ));
    body = match detail {
        Detail::PresetPair(name, mcp_id) => body.child(preset_pair_view(p, &rows, name, mcp_id)),
        Detail::Item(kind, id) => body.child(item_view(ui, p, &rows, *kind, id)),
    };
    scroll().flex_1().child(body)
}
