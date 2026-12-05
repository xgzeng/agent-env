//! On-demand details for the current project and Library selection.
use agent_env::engine::{MutationIntent, SkillStatus};
use agent_env::git::GitAwareness;
use agent_env::library::{Kind, TargetStatus};
use agent_env::mcp::registry::Connection;
use nsh_base::theme;
use nsh_core::prelude::*;

use super::{Project, Ui, action};

#[derive(Clone)]
pub(super) enum Detail {
    Item(Kind, String),
    Agent(String),
    Git,
}

fn git_status(status: &GitAwareness) -> String {
    match status {
        GitAwareness::NotARepo => "Outside a Git worktree".into(),
        GitAwareness::NoManagedSkills => "No managed paths".into(),
        GitAwareness::Ignored => "Managed paths are ignored".into(),
        GitAwareness::Tracked => "Managed paths are tracked".into(),
        GitAwareness::UntrackedOrMixed { untracked, tracked } => {
            format!("{tracked} tracked, {untracked} untracked")
        }
    }
}

pub(super) fn page(ui: &Ui, p: &Project, detail: &Detail) -> impl IntoElement + use<> {
    let back = ui.clone();
    let mut body = view()
        .gap_2()
        .p_5()
        .child(action("Back to project", move || {
            back.edit(|w| w.detail = None)
        }));
    let heading = |name: &str| {
        text(name.to_owned())
            .text_size(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
    };
    match detail {
        Detail::Git => {
            body = body
                .child(heading("Git tracking"))
                .child(text(git_status(&p.plan.initial_state.git_awareness)))
                .child(text(if p.plan.target_manifest.gitignore {
                    "Managed .gitignore enabled"
                } else {
                    "Managed .gitignore disabled"
                }));
        }
        Detail::Agent(key) => {
            if let Some(agent) = p
                .plan
                .target_state
                .agents
                .iter()
                .find(|a| &a.info.key == key)
            {
                body = body
                    .child(heading(&agent.info.display_name))
                    .child(text(format!("Agent ID · {key}")))
                    .child(text(if agent.project_disabled {
                        "Excluded from this project"
                    } else {
                        "Active in this project"
                    }));
                if agent.target_dir.is_empty() || agent.target_dir == ".agents/skills" {
                    body = body.child(text("MCP only"));
                } else {
                    body = body.child(text(format!("Skill directory · {}", agent.target_dir)));
                }
                if !agent.shared_active_peers.is_empty() {
                    body = body.child(text(format!(
                        "Shared with active agents · {}",
                        agent.shared_active_peers.join(", ")
                    )));
                }
                if p.plan
                    .mcp
                    .as_ref()
                    .is_some_and(|m| m.eligible_targets.iter().any(|t| t.agent_key() == key))
                {
                    body = body.child(text("Eligible MCP target"));
                }
            } else {
                body = body
                    .child(heading(key))
                    .child(text("Agent is no longer eligible."));
            }
        }
        Detail::Item(kind, id) => {
            let rows = p.library();
            if let Some(row) = rows.get(kind).and_then(|group| group.get(id)) {
                body = body
                    .child(heading(&row.label))
                    .child(text(kind.label()).text_color(|| theme().muted_foreground))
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
                    .flat_map(|(_, group)| group.iter())
                    .filter(|(_, r)| r.draft.enabled && r.members.contains(id))
                    .map(|(name, _)| name.as_str())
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
                            row.members.iter().cloned().collect::<Vec<_>>().join(", ")
                        )
                    }));
                }
                if *kind == Kind::McpServer {
                    if let Some(server) = p.registry().and_then(|r| r.servers.get(id)) {
                        body = body.child(text(match server.connection {
                            Connection::Stdio { .. } => "Transport · stdio",
                            Connection::Http { .. } => "Transport · Streamable HTTP",
                        }));
                    }
                    for (target, status) in &row.targets {
                        let file = p
                            .saved_mcp()
                            .and_then(|plan| plan.files.iter().find(|f| f.target == *target));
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
                        body = body.child(text(format!("{} · {reason}", target.agent_key())));
                        if let Some(file) = file {
                            for action in file.actions.iter().filter(|a| &a.server == id) {
                                body = body.child(text(format!(
                                    "{} · {}",
                                    file.target.relative_path(),
                                    action.kind
                                )));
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
                    if row.draft.enabled
                        && matches!(
                            skill.status,
                            SkillStatus::EnabledOutdated | SkillStatus::EnabledModified
                        )
                    {
                        let ui = ui.clone();
                        let queued = p.update_queued(id);
                        let id = id.clone();
                        if queued {
                            body = body.child(text("Skill update pending"));
                        } else {
                            body = body.child(action("Queue skill update", move || {
                                ui.stage(MutationIntent::UpdateSkills(vec![id.clone()]));
                            }));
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
                            body = body.child(text(doc.body));
                        } else {
                            body = body.child(text("SKILL.md unavailable"));
                        }
                    }
                }
            } else {
                body = body
                    .child(heading(id))
                    .child(text("Item is no longer in the Library."));
            }
        }
    }
    scroll().flex_1().child(body)
}
