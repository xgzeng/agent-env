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
