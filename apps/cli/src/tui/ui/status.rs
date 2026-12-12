//! Dynamic `Status` pane formatting, shared preset member counts, and typed MCP server status.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use agent_env::engine::{EvaluatedSkill, RepairReason, SkillProvenance, SkillStatus};
use agent_env::library::{Kind, Row, TargetStatus};
use agent_env::mcp::McpSelection;

use crate::tui::app::{AppState, ListItem};

#[derive(Default, Clone, Copy)]
pub(super) struct PresetCounts {
    pub(super) total: usize,
    pub(super) active: usize,
    pub(super) overridden: usize,
    pub(super) drifted: usize,
}

pub(super) fn skill_preset_counts(app: &AppState, name: &str) -> PresetCounts {
    let Some(members) = app.state.preset_members.get(name) else {
        return PresetCounts::default();
    };
    PresetCounts {
        total: members.len(),
        active: members
            .iter()
            .filter(|s| app.state.effective_enabled.contains(*s))
            .count(),
        overridden: members
            .iter()
            .filter(|s| {
                app.state
                    .skills
                    .get(*s)
                    .is_some_and(|sk| matches!(sk.status, SkillStatus::DisabledOverride))
            })
            .count(),
        drifted: members.iter().filter(|s| app.skill_is_drifted(s)).count(),
    }
}

pub(super) fn mcp_preset_counts(
    app: &AppState,
    id: &str,
    selection: &McpSelection,
) -> PresetCounts {
    let Some(preset) = app.mcp_registry.presets.get(id) else {
        return PresetCounts::default();
    };
    PresetCounts {
        total: preset.members.len(),
        active: preset
            .members
            .intersection(&selection.enabled_servers)
            .count(),
        overridden: preset
            .members
            .iter()
            .filter(|member| selection.disabled_servers.contains(*member))
            .count(),
        drifted: preset
            .members
            .iter()
            .filter(|member| {
                app.library_row(Kind::McpServer, member)
                    .is_some_and(|server| server.repair)
            })
            .count(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum McpServerStatus {
    RegistryUnavailable,
    Missing,
    Conflict,
    Unsupported,
    Override,
    NeedRepair,
    NoTarget,
    EnabledInSync,
    Available,
}

impl McpServerStatus {
    pub(super) fn classify(row: &Row, defined: bool) -> Self {
        if row.registry_unavailable {
            Self::RegistryUnavailable
        } else if !defined {
            Self::Missing
        } else if row
            .targets
            .values()
            .any(|status| *status == TargetStatus::Conflict)
        {
            Self::Conflict
        } else if row
            .targets
            .values()
            .any(|status| *status == TargetStatus::Unsupported)
        {
            Self::Unsupported
        } else if row.draft.disabled {
            Self::Override
        } else if row.repair {
            Self::NeedRepair
        } else if row.draft.enabled && row.targets.is_empty() {
            Self::NoTarget
        } else if row.draft.enabled {
            Self::EnabledInSync
        } else {
            Self::Available
        }
    }

    pub(super) const fn table_cell(self) -> (&'static str, Color) {
        match self {
            Self::RegistryUnavailable => ("Registry unavailable", Color::Red),
            Self::Missing => ("Missing", Color::Red),
            Self::Conflict => ("Conflict", Color::Red),
            Self::Unsupported => ("Unsupported", Color::Red),
            Self::Override => ("Override", Color::DarkGray),
            Self::NeedRepair => ("NeedRepair", Color::Yellow),
            Self::NoTarget => ("No target", Color::Yellow),
            Self::EnabledInSync | Self::Available => ("", Color::DarkGray),
        }
    }

    pub(super) const fn preview_label(self) -> &'static str {
        match self {
            Self::RegistryUnavailable => "Registry unavailable",
            Self::Missing => "Missing from Registry",
            Self::Conflict => "Conflict",
            Self::Unsupported => "Unsupported mapping",
            Self::Override => "Disabled (Override)",
            Self::NeedRepair => "Enabled (NeedRepair)",
            Self::NoTarget => "Enabled (No eligible target)",
            Self::EnabledInSync => "Enabled (In Sync)",
            Self::Available => "Available in Registry",
        }
    }

    fn status_line(self, deployed: usize) -> (&'static str, Color, String) {
        match self {
            Self::RegistryUnavailable => (
                "Registry unavailable",
                Color::Red,
                "MCP registry could not be read (R to refresh)".to_string(),
            ),
            Self::Missing => (
                "Missing from Registry",
                Color::Red,
                "requested server is missing from local MCP registry".to_string(),
            ),
            Self::Conflict => (
                "Conflict",
                Color::Red,
                "conflicting native MCP entry detected (Enter to inspect target files)".to_string(),
            ),
            Self::Unsupported => (
                "Unsupported",
                Color::Red,
                "transport or credential mapping is unsupported on a target agent".to_string(),
            ),
            Self::Override => (
                "Disabled (Override)",
                Color::DarkGray,
                "excluded via [mcps] override (`false`) over enabled preset (Space to re-enable)"
                    .to_string(),
            ),
            Self::NeedRepair => (
                "Enabled (NeedRepair)",
                Color::Yellow,
                "native agent configuration needs reconciliation (r to repair)".to_string(),
            ),
            Self::NoTarget => (
                "Enabled (No target)",
                Color::Yellow,
                "selected in manifest, but no active project agent supports MCP deployment"
                    .to_string(),
            ),
            Self::EnabledInSync => (
                "Enabled (In Sync)",
                Color::Green,
                format!("native config synced across {deployed} target agent(s)"),
            ),
            Self::Available => (
                "Available",
                Color::DarkGray,
                "available in local MCP registry, not enabled in this project (Space to enable)"
                    .to_string(),
            ),
        }
    }
}

pub(super) fn mcp_server_preset_names(app: &AppState, server_id: &str) -> Vec<String> {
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

struct SelectedStatusLine {
    subject: String,
    status_label: &'static str,
    status_color: Color,
    detail: String,
}

pub(super) fn status_paragraph(app: &AppState) -> Paragraph<'static> {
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
    let Some(item) = app.selected_item() else {
        return no_selection_status();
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
            describe_single_preset_status(
                subject,
                app.manifest.presets.is_enabled(name),
                skill_preset_counts(app, name),
                "skills",
                "skill(s)",
                "Skills Manager",
            )
        }
        ListItem::VirtualGroup { .. } => no_selection_status(),
        ListItem::Skill { name, .. } => {
            describe_skill_status(&app.state.skills[name], app.state.any_missing_preset)
        }
    }
}

fn no_selection_status() -> SelectedStatusLine {
    SelectedStatusLine {
        subject: String::new(),
        status_label: "No selection",
        status_color: Color::DarkGray,
        detail: "no items match the current search or filters (Esc to clear)".to_string(),
    }
}

fn describe_single_preset_status(
    subject: String,
    enabled: bool,
    counts: PresetCounts,
    plural_noun: &str,
    member_noun: &str,
    source_name: &str,
) -> SelectedStatusLine {
    let PresetCounts {
        total,
        active,
        overridden,
        drifted,
    } = counts;
    if enabled {
        if total == 0 {
            SelectedStatusLine {
                subject,
                status_label: "Enabled",
                status_color: Color::Green,
                detail: format!("0 member {plural_noun} in {source_name}"),
            }
        } else if active == total {
            let (status_color, detail) = if drifted > 0 {
                (
                    Color::Yellow,
                    format!(
                        "{active}/{total} {plural_noun} active, {drifted} drifted/need repair (r to repair)"
                    ),
                )
            } else {
                (
                    Color::Green,
                    format!("{active}/{total} {plural_noun} active and in sync"),
                )
            };
            SelectedStatusLine {
                subject,
                status_label: "Enabled",
                status_color,
                detail,
            }
        } else {
            let mut notes = vec![format!("{active}/{total} {plural_noun} active")];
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
                "{active}/{total} member {plural_noun} enabled independently (Space to enable preset)"
            ),
        }
    } else {
        SelectedStatusLine {
            subject,
            status_label: "Disabled",
            status_color: Color::DarkGray,
            detail: format!("{total} member {member_noun} available (Space to enable)"),
        }
    }
}

fn describe_paired_preset_status(app: &AppState, name: &str, mcp_id: &str) -> SelectedStatusLine {
    let subject = format!("Preset {name}");
    let skill_enabled = app.manifest.presets.is_enabled(name);
    let mcp_enabled = app.library[&Kind::McpPreset][mcp_id].draft.enabled;

    let sc = skill_preset_counts(app, name);
    let mc = mcp_preset_counts(app, mcp_id, &app.mcp_selection());
    let drifted = sc.drifted + mc.drifted;
    let summary = format!(
        "{}/{} skill(s), {}/{} MCP server(s)",
        sc.active, sc.total, mc.active, mc.total
    );

    match (skill_enabled, mcp_enabled) {
        (true, true) if drifted > 0 => SelectedStatusLine {
            subject,
            status_label: "Enabled",
            status_color: Color::Yellow,
            detail: format!("{summary} active, {drifted} drifted/need repair (r to repair)"),
        },
        (true, true) if sc.active == sc.total && mc.active == mc.total => SelectedStatusLine {
            subject,
            status_label: "Enabled",
            status_color: Color::Green,
            detail: format!("{summary} active and in sync"),
        },
        (true, true) => SelectedStatusLine {
            subject,
            status_label: "Partial",
            status_color: Color::Yellow,
            detail: format!("{summary} active"),
        },
        (false, false) if sc.active > 0 || mc.active > 0 => SelectedStatusLine {
            subject,
            status_label: "Disabled (Partial)",
            status_color: Color::Yellow,
            detail: format!("{summary} enabled independently (Space to enable both)"),
        },
        (false, false) => SelectedStatusLine {
            subject,
            status_label: "Disabled",
            status_color: Color::DarkGray,
            detail: format!(
                "{} skill(s) and {} MCP server(s) available (Space to enable)",
                sc.total, mc.total
            ),
        },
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
    if !app.mcp_registry.presets.contains_key(id) {
        return SelectedStatusLine {
            subject,
            status_label: "Missing Preset",
            status_color: Color::Red,
            detail: "enabled in .agent-env.toml, not found in local MCP registry".into(),
        };
    }
    describe_single_preset_status(
        subject,
        row.draft.enabled,
        mcp_preset_counts(app, id, &app.mcp_selection()),
        "server(s)",
        "server(s)",
        "MCP registry",
    )
}

fn describe_mcp_server_status(app: &AppState, id: &str) -> SelectedStatusLine {
    let row = &app.library[&Kind::McpServer][id];
    let subject = format!("M {}", app.mcp_server_name(id));
    let defined = app.mcp_registry.servers.contains_key(id);
    let deployed = row
        .targets
        .values()
        .filter(|&&status| status == TargetStatus::Deployed)
        .count();
    let (status_label, status_color, primary) =
        McpServerStatus::classify(row, defined).status_line(deployed);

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

fn describe_skill_status(skill: &EvaluatedSkill, any_missing_preset: bool) -> SelectedStatusLine {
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
            "differing unmanaged copy exists at .agents/skills/{} (Press r to repair this skill)",
            skill.name
        ),
        SkillStatus::MissingFromLibrary => {
            "requested skill is missing from local Skills Manager".to_string()
        }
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
        SkillProvenance::Explicit => parts.push("explicitly enabled".to_string()),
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
        status_label: skill.status.label(),
        status_color,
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
