//! Human-readable CLI output and error rendering.

use crate::config::Manifest;
use crate::engine::{
    CommitOutcome, ExecutionSummary, GitignorePlan, PlannedMutation, ProjectState, SkillOpKind,
    SkillProvenance, SkillStatus,
};
use crate::error::{ConfirmableBlocker, HardBlocker};
use crate::git::GitAwareness;
use crate::skills_manager::Catalog;

/// Formats `agent-env status` output.
pub fn format_status(state: &ProjectState, manifest: &Manifest) -> String {
    let mut out = String::new();
    out.push_str(&format!("Project: {}\n", state.project_root.display()));
    out.push_str(&format!(
        "Git awareness: {}\n",
        format_git_awareness(&state.git_awareness)
    ));
    out.push_str(&format!("Auto-gitignore: {}\n", manifest.gitignore));

    if !state.missing_presets.is_empty() {
        let missing: Vec<_> = state.missing_presets.iter().cloned().collect();
        out.push_str(&format!("Missing Preset(s): {}\n", missing.join(", ")));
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

    out.push_str(&format!(
        "Summary: {enabled_count} enabled · {drifted_count} drifted/repair · {global_count} global\n"
    ));

    out.push_str("\nPresets:\n");
    if manifest.presets.enabled.is_empty() {
        out.push_str("  (none enabled)\n");
    } else {
        for p in &manifest.presets.enabled {
            if state.missing_presets.contains(p) {
                out.push_str(&format!("  [!] {p} (Missing Preset)\n"));
            } else {
                let members = state
                    .preset_members
                    .get(p)
                    .map(|m| m.len())
                    .unwrap_or(0);
                let active = state
                    .preset_members
                    .get(p)
                    .map(|m| {
                        m.iter()
                            .filter(|s| state.effective_enabled.contains(*s))
                            .count()
                    })
                    .unwrap_or(0);
                out.push_str(&format!("  [x] {p} ({active}/{members} active)\n"));
            }
        }
    }

    out.push_str("\nAgents:\n");
    out.push_str("  [canonical] .agents/skills (always deployed)\n");
    for agent in &state.agents {
        let mark = if agent.project_disabled { "[ ]" } else { "[x]" };
        let note = agent_shared_note(agent);
        out.push_str(&format!(
            "  {mark} {} ({}) — {}{}\n",
            agent.info.display_name,
            agent.info.key,
            agent_destination(agent),
            note
        ));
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
            out.push_str(&format!(
                "  - {}: {}{prov}{global}\n",
                skill.name,
                skill.status.label()
            ));
        }
    }

    out
}

/// Formats `agent-env list` output.
pub fn format_skill_list(
    state: &ProjectState,
    enabled_only: bool,
    global_only: bool,
    drifted_only: bool,
    preset_filter: Option<&str>,
    tag_filter: Option<&str>,
) -> String {
    let mut rows = Vec::new();
    for skill in state.skills.values() {
        if enabled_only && !skill.status.is_effectively_enabled() {
            continue;
        }
        if global_only && !skill.is_global {
            continue;
        }
        if drifted_only && !skill.status.is_drifted_or_repair() {
            continue;
        }
        if let Some(p) = preset_filter {
            let in_preset = skill
                .catalog_entry
                .as_ref()
                .is_some_and(|c| c.presets.iter().any(|x| x == p));
            if !in_preset {
                continue;
            }
        }
        if let Some(t) = tag_filter {
            let has_tag = skill
                .catalog_entry
                .as_ref()
                .is_some_and(|c| c.tags.iter().any(|x| x == t));
            if !has_tag {
                continue;
            }
        }
        rows.push(skill);
    }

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
        out.push_str(&format!(
            "{mark} {:<24} {}{prov}{global}\n",
            skill.name,
            skill.status.label()
        ));
    }
    out
}

/// Formats `agent-env preset list` output.
pub fn format_preset_list(state: &ProjectState, catalog: &Catalog, manifest: &Manifest) -> String {
    let mut out = String::new();
    for preset in &catalog.presets {
        let enabled = manifest.presets.enabled.contains(&preset.name);
        let mark = if enabled { "[x]" } else { "[ ]" };
        let members = state.preset_members.get(&preset.name);
        let total = members.map(|m| m.len()).unwrap_or(0);
        let active = members
            .map(|m| {
                m.iter()
                    .filter(|s| state.effective_enabled.contains(*s))
                    .count()
            })
            .unwrap_or(0);
        let overridden = members
            .map(|m| {
                m.iter()
                    .filter(|s| manifest.skills.disabled.contains(*s))
                    .count()
            })
            .unwrap_or(0);
        let override_note = if overridden > 0 {
            format!(" · {overridden} overridden")
        } else {
            String::new()
        };
        out.push_str(&format!(
            "{mark} {} ({active}/{total} active{override_note})\n",
            preset.name
        ));
    }
    for missing in &state.missing_presets {
        out.push_str(&format!("[!] {missing} (Missing Preset)\n"));
    }
    if out.is_empty() {
        out.push_str("No presets found.\n");
    }
    out
}

/// Formats `agent-env agents list` output, including shared-directory notes.
pub fn format_agents_list(state: &ProjectState) -> String {
    let mut out = String::new();
    out.push_str("Canonical directory: .agents/skills (always deployed)\n");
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
        out.push_str(&format!(
            "- {} ({}) [{}]: {}{}\n",
            agent.info.key,
            agent.info.display_name,
            status,
            agent_destination(agent),
            note
        ));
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
                .map(|action| format!("  {}", format_mcp_action(file.target, action)))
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

/// Formats an [`ExecutionSummary`] after a successful commit.
pub fn format_summary(summary: &ExecutionSummary, state_after: Option<&ProjectState>) -> String {
    let mut lines = Vec::new();
    if summary.manifest_written {
        lines.push("Updated .agent-env.toml".to_string());
    }
    if !summary.copied_or_updated.is_empty() {
        lines.push(format!(
            "Deployed/updated: {}",
            summary.copied_or_updated.join(", ")
        ));
    }
    if !summary.adopted.is_empty() {
        lines.push(format!("Adopted: {}", summary.adopted.join(", ")));
    }
    if !summary.repaired_links.is_empty() {
        lines.push(format!(
            "Repaired links: {}",
            summary.repaired_links.join(", ")
        ));
    }
    if !summary.removed.is_empty() {
        lines.push(format!("Removed: {}", summary.removed.join(", ")));
    }
    if !summary.unlinked_dangling.is_empty() {
        lines.push(format!(
            "Unlinked dangling symlinks: {}",
            summary.unlinked_dangling.join(", ")
        ));
    }
    lines.extend(
        summary
            .mcp_actions
            .iter()
            .map(|(target, action)| format_mcp_action(*target, action)),
    );
    if summary.gitignore_updated {
        lines.push("Updated managed block in .gitignore".to_string());
    }
    if summary.gitignore_removed {
        lines.push("Removed managed block from .gitignore".to_string());
    }
    if let Some(st) = state_after {
        for agent in &st.agents {
            if agent.project_disabled && agent.dir_actively_linked {
                lines.push(format!(
                    "Note: {} disabled (shared dir {} still linked via {})",
                    agent.info.key,
                    agent.target_dir,
                    agent.shared_active_peers.join(", ")
                ));
            }
        }
    }
    for warning in &summary.warnings {
        lines.push(format!("Warning: {warning}"));
    }
    if lines.is_empty() {
        lines.push("Already in sync (no changes).".to_string());
    }
    format!("{}\n", lines.join("\n"))
}

pub(super) fn format_mcp_action(
    target: crate::mcp::paths::Target,
    action: &crate::mcp::plan::Action,
) -> String {
    format!(
        "{} MCP server '{}' for {} at {}",
        action.kind,
        action.server,
        target.agent_key(),
        target.relative_path()
    )
}

pub(super) fn format_mcp_plan(plan: &crate::mcp::plan::Plan) -> String {
    use std::fmt::Write;

    let mut output = String::new();
    for file in &plan.files {
        if file.pending && file.actions.is_empty() {
            let _ = writeln!(
                output,
                "Recover MCP file at {}",
                file.target.relative_path()
            );
        }
        for action in &file.actions {
            let _ = writeln!(output, "{}", format_mcp_action(file.target, action));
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

pub(super) fn format_mcp_status(plan: &crate::mcp::plan::Plan) -> String {
    use std::fmt::Write;

    let mut output = String::new();
    if !plan.eligible_targets.is_empty() {
        let keys: Vec<_> = plan
            .eligible_targets
            .iter()
            .map(|target| target.agent_key())
            .collect();
        let _ = writeln!(output, "MCP project targets: {}", keys.join(", "));
    }
    for file in &plan.files {
        for (id, status) in &file.statuses {
            let _ = writeln!(
                output,
                "MCP server '{id}' for {} at {}: {}",
                file.target.agent_key(),
                file.target.relative_path(),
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
        out.push_str(&format!("  - {b}\n"));
    }
    out
}

/// Formats Class B confirmable blockers with explicit `--force` guidance.
pub fn format_confirmable_blockers(blockers: &[ConfirmableBlocker]) -> String {
    let mut out = String::from("Confirmation required before overwriting/deleting:\n");
    for b in blockers {
        out.push_str(&format!("  - {b}\n"));
    }
    out.push_str("Re-run with --force to confirm and apply these changes.\n");
    out
}

/// Renders a [`CommitOutcome`] to stdout/stderr or returns an error exit message.
pub fn render_outcome(outcome: &CommitOutcome, state_after: Option<&ProjectState>) -> Result<String, String> {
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
        } => Err(format!(
            "{error}\nManifest saved: {}\n{}Pending actions:\n{}",
            summary.manifest_written,
            format_summary(summary, state_after),
            pending.join("\n")
        )),
    }
}

fn agent_shared_note(agent: &crate::engine::AgentState) -> String {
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

fn agent_destination(agent: &crate::engine::AgentState) -> &str {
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
