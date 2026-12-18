//! Dynamic `Status` pane formatting, shared preset member counts, and typed MCP server status.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use agent_env::ResourceKind;
use agent_env::mcp::health::Availability;
use agent_env::project::McpSelection;
use agent_env::project::items::{ProjectItem, TargetStatus};
use agent_env::project::{EvaluatedSkill, RepairReason, SkillProvenance, SkillStatus};

use crate::tui::app::{AppState, ListItem};

#[derive(Default, Clone, Copy)]
pub(super) struct PresetCounts {
    pub(super) total: usize,
    pub(super) active: usize,
    pub(super) overridden: usize,
    pub(super) drifted: usize,
    pub(super) skill_total: usize,
    pub(super) skill_active: usize,
    pub(super) mcp_total: usize,
    pub(super) mcp_active: usize,
}

pub(super) fn preset_counts(app: &AppState, name: &str, selection: &McpSelection) -> PresetCounts {
    let Some(preset) = app
        .item(ResourceKind::Preset, name)
        .and_then(|row| row.preset.as_ref())
    else {
        return PresetCounts::default();
    };
    let skill_total = preset.skills.len();
    let skill_active = preset
        .skills
        .iter()
        .filter(|s| app.project.state().effective_enabled.contains(*s))
        .count();
    let skill_overridden = preset
        .skills
        .iter()
        .filter(|s| {
            app.project
                .state()
                .skills
                .get(*s)
                .is_some_and(|sk| matches!(sk.status, SkillStatus::DisabledOverride))
        })
        .count();
    let skill_drifted = preset
        .skills
        .iter()
        .filter(|s| app.skill_is_drifted(s))
        .count();

    let mcp_total = preset.mcps.len();
    let mcp_active = preset.mcps.intersection(&selection.enabled_servers).count();
    let mcp_overridden = preset
        .mcps
        .iter()
        .filter(|member| selection.disabled_servers.contains(*member))
        .count();
    let mcp_drifted = preset
        .mcps
        .iter()
        .filter(|member| {
            app.item(ResourceKind::McpServer, member)
                .is_some_and(|server| server.repair)
        })
        .count();

    PresetCounts {
        total: skill_total + mcp_total,
        active: skill_active + mcp_active,
        overridden: skill_overridden + mcp_overridden,
        drifted: skill_drifted + mcp_drifted,
        skill_total,
        skill_active,
        mcp_total,
        mcp_active,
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
    pub(super) fn classify(row: &ProjectItem, defined: bool) -> Self {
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
        } else if row.selection.disabled {
            Self::Override
        } else if row.repair {
            Self::NeedRepair
        } else if row.selection.enabled && row.targets.is_empty() {
            Self::NoTarget
        } else if row.selection.enabled {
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
    let mut names: Vec<String> = app
        .project
        .registry()
        .presets
        .values()
        .filter(|preset| preset.mcps.contains(server_id))
        .map(|preset| preset.name.trim().to_owned())
        .collect();
    names.sort();
    names
}

fn mcp_server_active_preset_names(app: &AppState, server_id: &str) -> Vec<String> {
    let mut names: Vec<String> = app
        .project
        .registry()
        .presets
        .iter()
        .filter(|(preset_id, preset)| {
            (app.project
                .manifest()
                .presets
                .is_enabled(preset.name.trim())
                || app.project.manifest().presets.is_enabled(preset_id))
                && preset.mcps.contains(server_id)
        })
        .map(|(_, preset)| preset.name.trim().to_owned())
        .collect();
    names.sort();
    names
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
        ListItem::McpServer { id, .. } => describe_mcp_server_status(app, id),
        ListItem::Preset { name, .. } => describe_preset_status(app, name),
        ListItem::VirtualGroup { .. } => no_selection_status(),
        ListItem::Skill { name, .. } => describe_skill_status(
            &app.project.state().skills[name],
            app.project.state().any_missing_preset,
        ),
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

fn describe_preset_status(app: &AppState, name: &str) -> SelectedStatusLine {
    let row = &app.items[&ResourceKind::Preset][name];
    let subject = format!("Preset {}", row.label);
    if row.registry_unavailable {
        return SelectedStatusLine {
            subject,
            status_label: "Registry unavailable",
            status_color: Color::Red,
            detail: "registry could not be read (R to refresh)".into(),
        };
    }
    if !row.defined {
        return SelectedStatusLine {
            subject,
            status_label: "Missing Preset",
            status_color: Color::Red,
            detail:
                "enabled in .agent-env.toml, not found in local registry (stale cleanup paused)"
                    .into(),
        };
    }

    let counts = preset_counts(app, name, &app.mcp_selection());
    let unavailable_mcps = app
        .item(ResourceKind::Preset, name)
        .and_then(|r| r.preset.as_ref())
        .map(|preset| {
            let selection = app.mcp_selection();
            preset
                .mcps
                .iter()
                .filter(|id| {
                    selection.enabled_servers.contains(*id)
                        && app
                            .mcp_server_health(id)
                            .is_some_and(|h| h.availability() == Availability::Unavailable)
                })
                .count()
        })
        .unwrap_or(0);
    let unavailable_note = if unavailable_mcps > 0 {
        format!(", {unavailable_mcps} MCP unavailable")
    } else {
        String::new()
    };
    let summary = match (counts.skill_total > 0, counts.mcp_total > 0) {
        (true, true) => format!(
            "{}/{} skill(s), {}/{} MCP server(s)",
            counts.skill_active, counts.skill_total, counts.mcp_active, counts.mcp_total
        ),
        (true, false) => format!("{}/{} skills", counts.skill_active, counts.skill_total),
        (false, true) => format!("{}/{} server(s)", counts.mcp_active, counts.mcp_total),
        (false, false) => "0 members".to_string(),
    };

    if row.selection.enabled {
        if counts.total == 0 {
            SelectedStatusLine {
                subject,
                status_label: "Enabled",
                status_color: Color::Green,
                detail: "0 members configured".into(),
            }
        } else if counts.active == counts.total {
            let (status_color, detail) = if counts.drifted > 0 {
                (
                    Color::Yellow,
                    format!(
                        "{summary} active, {} drifted/need repair (r to repair){unavailable_note}",
                        counts.drifted
                    ),
                )
            } else if unavailable_mcps > 0 {
                (
                    Color::Red,
                    format!("{summary} active{unavailable_note} (c to recheck)"),
                )
            } else {
                (Color::Green, format!("{summary} active and in sync"))
            };
            SelectedStatusLine {
                subject,
                status_label: "Enabled",
                status_color,
                detail,
            }
        } else {
            let mut notes = vec![format!("{summary} active")];
            if counts.overridden > 0 {
                notes.push(format!("{} overridden off", counts.overridden));
            }
            if counts.drifted > 0 {
                notes.push(format!("{} drifted/need repair", counts.drifted));
            }
            if unavailable_mcps > 0 {
                notes.push(format!("{unavailable_mcps} MCP unavailable"));
            }
            SelectedStatusLine {
                subject,
                status_label: "Partial",
                status_color: Color::Yellow,
                detail: notes.join(", "),
            }
        }
    } else if counts.active > 0 {
        SelectedStatusLine {
            subject,
            status_label: "Disabled (Partial)",
            status_color: Color::Yellow,
            detail: format!("{summary} enabled independently (Space to enable preset)"),
        }
    } else {
        let avail = match (counts.skill_total > 0, counts.mcp_total > 0) {
            (true, true) => format!(
                "{} skill(s) and {} MCP server(s)",
                counts.skill_total, counts.mcp_total
            ),
            (true, false) => format!("{} member skill(s)", counts.skill_total),
            (false, true) => format!("{} member server(s)", counts.mcp_total),
            (false, false) => "0 members".to_string(),
        };
        SelectedStatusLine {
            subject,
            status_label: "Disabled",
            status_color: Color::DarkGray,
            detail: format!("{avail} available (Space to enable)"),
        }
    }
}

fn describe_mcp_server_status(app: &AppState, id: &str) -> SelectedStatusLine {
    let row = &app.items[&ResourceKind::McpServer][id];
    let subject = format!("M {}", app.mcp_server_name(id));
    let defined = app.project.registry().mcp_servers.contains_key(id);
    let deployed = row
        .targets
        .values()
        .filter(|&&status| status == TargetStatus::Deployed)
        .count();
    let (status_label, status_color, primary) =
        McpServerStatus::classify(row, defined).status_line(deployed);

    let mut parts = vec![primary];
    let active_presets = mcp_server_active_preset_names(app, id);
    if !active_presets.is_empty() && !row.selection.disabled {
        parts.push(format!("via preset {}", active_presets.join(", ")));
    } else if row.selection.direct {
        parts.push("explicitly enabled".to_string());
    }
    if let Some(health) = app.mcp_server_health(id) {
        let live = match health.availability() {
            Availability::Checking => "checking availability…".to_owned(),
            Availability::Available => format!("live: {}", health.summary_line()),
            Availability::Unavailable => format!("live: Unavailable — {}", health.summary_line()),
        };
        parts.push(live);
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
