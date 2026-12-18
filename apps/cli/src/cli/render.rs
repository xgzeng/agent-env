//! Human-readable CLI output and error rendering.

use std::fmt::Write as _;

use agent_env::blocker::{ConfirmableBlocker, HardBlocker};
use agent_env::project::git::GitAwareness;
use agent_env::project::manifest::Manifest;
use agent_env::project::{
    CommitOutcome, GitignorePlan, PlannedMutation, ProjectState, SkillOpKind, SkillProvenance,
    SkillStatus,
};
use agent_env::registry::Registry;

/// Filter criteria for [`format_skill_list`].
#[derive(Debug, Default, Clone, Copy)]
pub struct SkillListFilter<'a> {
    pub enabled_only: bool,
    pub global_only: bool,
    pub drifted_only: bool,
    pub preset: Option<&'a str>,
    pub tag: Option<&'a str>,
}

impl SkillListFilter<'_> {
    pub fn is_active(&self) -> bool {
        self.enabled_only
            || self.global_only
            || self.drifted_only
            || self.preset.is_some()
            || self.tag.is_some()
    }
}

/// Formats `agent-env status` output.
pub fn format_status(
    state: &ProjectState,
    registry: Option<&Registry>,
    manifest: &Manifest,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Project: {}", state.project_root.display());
    let _ = writeln!(
        out,
        "Git awareness: {}",
        format_git_awareness(&state.git_awareness)
    );
    let _ = writeln!(out, "Auto-gitignore: {}", manifest.gitignore);

    if !state.missing_presets.is_empty() {
        let missing: Vec<_> = state.missing_presets.iter().cloned().collect();
        let _ = writeln!(out, "Missing Preset(s): {}", missing.join(", "));
    }

    let enabled_count = state
        .skills
        .values()
        .filter(|s| s.status.is_effectively_enabled())
        .count();
    let drifted_count = state
        .skills
        .values()
        .filter(|s| s.status.is_drifted_or_repair())
        .count();
    let global_count = state.skills.values().filter(|s| s.is_global).count();

    let _ = writeln!(
        out,
        "Summary: {enabled_count} enabled · {drifted_count} drifted/repair · {global_count} global"
    );

    out.push_str("\nPresets:\n");
    let enabled_presets: Vec<&str> = manifest.presets.enabled_keys().collect();
    if enabled_presets.is_empty() {
        out.push_str("  (none enabled)\n");
    } else {
        let mcp_selection = registry.map(|reg| manifest.mcp_selection(reg));
        for p in enabled_presets {
            if state.missing_presets.contains(p) {
                let _ = writeln!(out, "  [!] {p} (Missing Preset)");
            } else if let Some((_, preset)) = registry.and_then(|reg| reg.find_preset(p)) {
                let name = preset.name.trim();
                let (active, total) = preset_active_counts(state, preset, mcp_selection.as_ref());
                let _ = writeln!(out, "  [x] {name} ({active}/{total} active)");
            }
        }
    }

    out.push_str("\nAgents:\n");
    out.push_str("  [canonical] .agents/skills (always deployed)\n");
    for agent in &state.agents {
        let mark = if agent.project_disabled { "[ ]" } else { "[x]" };
        let note = agent_shared_note(agent);
        let _ = writeln!(
            out,
            "  {mark} {} ({}) — {}{note}",
            agent.display_name,
            agent.key,
            agent_destination(agent),
        );
    }

    out.push_str("\nSkills:\n");
    let relevant: Vec<_> = state
        .skills
        .values()
        .filter(|s| {
            s.status.is_effectively_enabled()
                || matches!(
                    s.status,
                    SkillStatus::Stale { .. }
                        | SkillStatus::DisabledOverride
                        | SkillStatus::Unmanaged
                )
        })
        .collect();

    if relevant.is_empty() {
        out.push_str("  (no project-configured or local skills)\n");
    } else {
        for skill in relevant {
            let prov = format_provenance(&skill.provenance);
            let global = if skill.is_global { " [Global]" } else { "" };
            let _ = writeln!(
                out,
                "  - {}: {}{prov}{global}",
                skill.name,
                skill.status.label()
            );
        }
    }

    out
}

/// Formats `agent-env list` output.
pub fn format_skill_list(state: &ProjectState, filter: SkillListFilter<'_>) -> String {
    let rows: Vec<_> = state
        .skills
        .values()
        .filter(|skill| {
            (!filter.enabled_only || skill.status.is_effectively_enabled())
                && (!filter.global_only || skill.is_global)
                && (!filter.drifted_only || skill.status.is_drifted_or_repair())
                && filter.preset.is_none_or(|p| {
                    state
                        .preset_members
                        .get(p)
                        .is_some_and(|members| members.contains(&skill.name))
                })
                && filter.tag.is_none_or(|t| {
                    skill
                        .catalog_entry
                        .as_ref()
                        .is_some_and(|c| c.tags.iter().any(|x| x == t))
                })
        })
        .collect();

    if rows.is_empty() {
        return "No matching skills.\n".to_string();
    }

    let mut out = String::new();
    for skill in rows {
        let mark = if skill.status.is_effectively_enabled() {
            "[x]"
        } else {
            "[ ]"
        };
        let prov = format_provenance(&skill.provenance);
        let global = if skill.is_global { " · Global" } else { "" };
        let _ = writeln!(
            out,
            "{mark} {:<24} {}{prov}{global}",
            skill.name,
            skill.status.label()
        );
    }
    out
}

/// Formats `agent-env preset list` output.
pub fn format_preset_list(
    state: &ProjectState,
    registry: Option<&Registry>,
    manifest: &Manifest,
) -> String {
    let mut out = String::new();
    if let Some(reg) = registry {
        let mcp_selection = manifest.mcp_selection(reg);
        let mut presets: Vec<(&str, &agent_env::preset::Preset)> = reg
            .presets
            .iter()
            .map(|(id, preset)| (id.as_str(), preset))
            .collect();
        presets.sort_by(|(_, a), (_, b)| a.name.trim().cmp(b.name.trim()));
        for (reg_id, preset) in presets {
            let name = preset.name.trim();
            let mark = if manifest.presets.is_enabled(name) || manifest.presets.is_enabled(reg_id) {
                "[x]"
            } else {
                "[ ]"
            };
            let (active, total) = preset_active_counts(state, preset, Some(&mcp_selection));
            let skill_overridden = preset
                .skills
                .iter()
                .filter(|s| manifest.skills.is_disabled(s))
                .count();
            let mcp_overridden = preset
                .mcps
                .iter()
                .filter(|m| mcp_selection.disabled_servers.contains(*m))
                .count();
            let overridden = skill_overridden + mcp_overridden;
            let override_note = if overridden > 0 {
                format!(" · {overridden} overridden")
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "{mark} {name} ({active}/{total} active{override_note})"
            );
        }
    }
    for missing in &state.missing_presets {
        let _ = writeln!(out, "[!] {missing} (Missing Preset)");
    }
    if out.is_empty() {
        out.push_str("No presets found.\n");
    }
    out
}

/// Formats `agent-env agents list` output, including shared-directory notes.
pub fn format_agents_list(state: &ProjectState) -> String {
    let mut out = String::from("Canonical directory: .agents/skills (always deployed)\n");
    if state.agents.is_empty() {
        out.push_str("No installed & globally-enabled non-canonical agents.\n");
        return out;
    }
    for agent in &state.agents {
        let status = if agent.project_disabled {
            "disabled"
        } else {
            "active"
        };
        let note = agent_shared_note(agent);
        let _ = writeln!(
            out,
            "- {} ({}) [{status}]: {}{note}",
            agent.key,
            agent.display_name,
            agent_destination(agent),
        );
    }
    out
}

/// Formats planned actions and destructive-action guards for `agent-env sync --dry-run`.
pub(super) fn format_sync_preview(plan: &PlannedMutation) -> String {
    let mut lines = vec!["Sync preview (no project changes applied)".to_string()];
    if plan.manifest_changed {
        lines.push("  Update .agent-env.toml".to_string());
    }
    if plan.pending_cleanup_count > 0 {
        lines.push(format!(
            "  Recover {} pending cleanup record(s)",
            plan.pending_cleanup_count
        ));
    }

    for op in &plan.skill_ops {
        let skill = &plan.target_state.skills[&op.skill];
        let action = match &op.kind {
            SkillOpKind::CopyAndRecord { .. } => match skill.status {
                SkillStatus::ConflictUnmanaged => "Replace unmanaged copy",
                SkillStatus::EnabledOutdated | SkillStatus::EnabledModified => "Update",
                _ => "Deploy",
            },
            SkillOpKind::AdoptAndRecord { .. } => "Adopt existing copy",
            SkillOpKind::RepairHashAndLinks { .. } => {
                "Repair deployment record and reconcile symlinks"
            }
            SkillOpKind::ReconcileLinksOnly => "Reconcile symlinks",
            SkillOpKind::GuardedRemove { on_disk: true, .. } => "Remove stale copy",
            SkillOpKind::GuardedRemove { on_disk: false, .. } => "Remove stale deployment record",
            SkillOpKind::UnlinkDanglingOnly { .. } => "Clean up dangling symlinks",
        };
        lines.push(format!("  {action}: {}", op.skill));

        let links_to_unlink = match &op.kind {
            SkillOpKind::GuardedRemove {
                links_to_unlink, ..
            }
            | SkillOpKind::UnlinkDanglingOnly { links_to_unlink } => links_to_unlink,
            _ => &op.obsolete_links,
        };
        for path in links_to_unlink {
            lines.push(format!("    Remove symlink if managed: {path}"));
        }
        for path in &skill.missing_links {
            lines.push(format!("    Create symlink: {path}"));
        }
        for path in &op.foreign_links_to_replace {
            lines.push(format!("    Replace existing entry with symlink: {path}"));
        }
    }

    if let Some(mcp) = &plan.mcp {
        lines.extend(mcp.files.iter().flat_map(|file| {
            file.actions
                .iter()
                .map(|action| format!("  {}", format_mcp_action(file.agent, action)))
        }));
    }
    match plan.gitignore_plan {
        GitignorePlan::None => {}
        GitignorePlan::Sync => {
            lines.push("  Refresh managed .gitignore block if needed".to_string())
        }
        GitignorePlan::Remove => {
            lines.push("  Remove managed .gitignore block if present".to_string())
        }
    }
    if lines.len() == 1 {
        lines.push("  No changes planned.".to_string());
    }
    for warning in &plan.warnings {
        lines.push(format!("Warning: {warning}"));
    }
    if !plan.confirmable_blockers.is_empty() {
        lines.push("Destructive changes:".to_string());
        for blocker in &plan.confirmable_blockers {
            lines.push(format!("  - {blocker}"));
        }
    }

    format!("{}\n", lines.join("\n"))
}

/// Formats MCP actions and execution summaries after a successful commit.
pub use agent_env::project::{format_mcp_action, format_summary};

pub(super) fn format_mcp_plan(plan: &agent_env::project::mcp::plan::Plan) -> String {
    let mut output = String::new();
    for file in &plan.files {
        let name = agent_env::agent::display_name(file.agent);
        if file.pending && file.actions.is_empty() {
            let _ = writeln!(output, "Recover MCP config for {name}");
        }
        for action in &file.actions {
            let _ = writeln!(output, "{}", format_mcp_action(file.agent, action));
        }
    }
    for warning in &plan.warnings {
        let _ = writeln!(output, "Warning: {warning}");
    }
    for blocker in &plan.blockers {
        let _ = writeln!(output, "Blocker: {blocker}");
    }
    for blocker in plan.confirmable_blockers() {
        let _ = writeln!(output, "Confirmation required: {blocker}");
    }
    output
}

pub(super) fn format_mcp_status(plan: &agent_env::project::mcp::plan::Plan) -> String {
    let mut output = String::new();
    if !plan.eligible_targets.is_empty() {
        let keys: Vec<_> = plan.eligible_targets.iter().copied().collect();
        let _ = writeln!(output, "MCP project targets: {}", keys.join(", "));
    }
    for file in &plan.files {
        for (id, status) in &file.statuses {
            let _ = writeln!(
                output,
                "MCP server '{id}' for {}: {}",
                file.agent,
                status.label()
            );
        }
    }
    output
}

/// Formats Class A hard blockers without ever mentioning `--force`.
pub fn format_hard_blockers(blockers: &[HardBlocker]) -> String {
    let mut out = String::from("Aborted due to hard blocker(s) (cannot proceed):\n");
    for b in blockers {
        let _ = writeln!(out, "  - {b}");
    }
    out
}

/// Formats Class B confirmable blockers with explicit `--force` guidance.
pub fn format_confirmable_blockers(blockers: &[ConfirmableBlocker]) -> String {
    let mut out = String::from("Confirmation required before overwriting/deleting:\n");
    for b in blockers {
        let _ = writeln!(out, "  - {b}");
    }
    out.push_str("Re-run with --force to confirm and apply these changes.\n");
    out
}

pub(super) fn format_partial_failure(
    error: impl std::fmt::Display,
    manifest_written: bool,
    summary_text: &str,
    pending: &[String],
) -> String {
    format!(
        "{error}\nManifest saved: {manifest_written}\n{summary_text}Pending actions:\n{}",
        pending.join("\n")
    )
}

/// Renders a [`CommitOutcome`] to stdout/stderr or returns an error exit message.
pub fn render_outcome(
    outcome: &CommitOutcome,
    state_after: Option<&ProjectState>,
) -> Result<String, String> {
    match outcome {
        CommitOutcome::Applied(summary) => Ok(format_summary(summary, state_after)),
        CommitOutcome::HardBlocked(blockers) => Err(format_hard_blockers(blockers)),
        CommitOutcome::NeedsConfirmation {
            blockers, revised, ..
        } => {
            if *revised && blockers.is_empty() {
                Err("The MCP plan changed during preflight. Preview and re-run the command.".into())
            } else {
                Err(format_confirmable_blockers(blockers))
            }
        }
        CommitOutcome::Partial {
            summary,
            pending,
            error,
        } => Err(format_partial_failure(
            error,
            summary.manifest_written,
            &format_summary(summary, state_after),
            pending,
        )),
    }
}

fn preset_active_counts(
    state: &ProjectState,
    preset: &agent_env::preset::Preset,
    mcp_selection: Option<&agent_env::project::McpSelection>,
) -> (usize, usize) {
    let active_skills = preset
        .skills
        .iter()
        .filter(|s| state.effective_enabled.contains(*s))
        .count();
    let active_mcps = mcp_selection.map_or(0, |sel| {
        preset.mcps.intersection(&sel.enabled_servers).count()
    });
    (
        active_skills + active_mcps,
        preset.skills.len() + preset.mcps.len(),
    )
}

fn agent_shared_note(agent: &agent_env::project::AgentState) -> String {
    if agent.project_disabled && agent.dir_actively_linked {
        format!(
            " — disabled (shared dir {} still linked via {})",
            agent.target_dir,
            agent.shared_active_peers.join(", ")
        )
    } else if !agent.shared_active_peers.is_empty() {
        format!(
            " (shared dir with {})",
            agent.shared_active_peers.join(", ")
        )
    } else {
        String::new()
    }
}

fn agent_destination(agent: &agent_env::project::AgentState) -> &str {
    if agent.target_dir.is_empty() || agent.target_dir == ".agents/skills" {
        "MCP targeting only; canonical skills stay available"
    } else {
        &agent.target_dir
    }
}

fn format_provenance(prov: &SkillProvenance) -> String {
    match prov {
        SkillProvenance::ViaPresets(ps) => format!(" (via {})", ps.join(", ")),
        SkillProvenance::Explicit => " (explicit)".to_string(),
        SkillProvenance::OverrideOff => " (override off)".to_string(),
        SkillProvenance::None => String::new(),
    }
}

fn format_git_awareness(git: &GitAwareness) -> String {
    match git {
        GitAwareness::NotARepo => "not a git repo".to_string(),
        GitAwareness::NoManagedSkills => "no managed skills".to_string(),
        GitAwareness::Ignored => "ignored".to_string(),
        GitAwareness::Tracked => "tracked".to_string(),
        GitAwareness::UntrackedOrMixed { untracked, tracked } => {
            format!("untracked/mixed ({untracked} untracked, {tracked} tracked)")
        }
    }
}

/// Formats registry servers and their effective project status.
pub(super) fn format_mcp_listing(registry: &Registry, manifest: &Manifest) -> String {
    let selection = manifest.mcp_selection(registry);
    let mut text = String::new();
    for (id, server) in &registry.mcp_servers {
        let status = if selection.disabled_servers.contains(id) {
            "Disabled override"
        } else if selection.enabled_servers.contains(id) {
            "Enabled"
        } else {
            "Available"
        };
        let _ = writeln!(text, "MCP server [{}] {}: {status}", id, server.name);
    }
    text
}
