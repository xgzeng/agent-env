//! Core project evaluation, mutation planning, and transactional execution engine.

pub mod exec;
pub mod plan;
pub mod state;

use std::path::Path;

use crate::error::AppError;
use crate::skills_manager::Catalog;

pub use exec::{CommitOutcome, ExecutionSummary, commit_mutation};
pub use plan::{
    GitignorePlan, MutationIntent, PlannedMutation, PlannedSkillOp, SkillOpKind, plan_mutation,
    plan_mutation_with_protected,
};
pub use state::{
    AgentState, EvaluatedSkill, ProjectState, RepairReason, SkillProvenance, SkillStatus,
    evaluate_project, evaluate_project_with_known_mcp_presets,
};

/// Plans and commits a single mutation intent in one call.
pub fn run_mutation(
    project_root: &Path,
    catalog: &Catalog,
    intent: &MutationIntent,
    force: bool,
) -> Result<CommitOutcome, AppError> {
    let plan = plan_mutation(project_root, catalog, intent)?;
    commit_mutation(project_root, catalog, &plan, None, force)
}

/// Formats a single MCP action for human-readable summaries and plans.
#[must_use]
pub fn format_mcp_action(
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

/// Formats a committed execution summary for CLI, TUI, and desktop reporting.
#[must_use]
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
