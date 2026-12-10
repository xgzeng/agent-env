//! Phase 2/3 transactional executor, advisory locking, Phase 3a re-preflight, and fault hooks.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};

use crate::blocker::{ConfirmableBlocker, HardBlocker};
use crate::config::{self, Manifest};
use crate::engine::plan::{
    GitignorePlan, MutationIntent, PlannedMutation, PlannedSkillOp, SkillOpKind,
    plan_mutation_with_protected,
};
use crate::fs_ops::{
    CleanupOp, LockOutcome, PendingCleanup, ProjectLock, canonicalize_project_root,
    check_containment, cleanup_recorded_entries, copy_skill_staged_with_hook, ensure_dir_contained,
    is_managed_symlink, relative_symlink_target, remove_dir_atomic,
};
use crate::git::{compute_managed_ignore_entries, remove_gitignore_block, sync_gitignore};
use crate::ledger::{DeployedSkill, StateLedger, now_utc_rfc3339};
use crate::skills_manager::Catalog;

/// Summary of applied changes returned by a successful transaction commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExecutionSummary {
    pub manifest_written: bool,
    pub copied_or_updated: Vec<String>,
    pub adopted: Vec<String>,
    pub repaired_links: Vec<String>,
    pub removed: Vec<String>,
    pub unlinked_dangling: Vec<String>,
    pub mcp_actions: Vec<(crate::mcp::paths::Target, crate::mcp::plan::Action)>,
    pub gitignore_updated: bool,
    pub gitignore_removed: bool,
    pub warnings: Vec<String>,
}

impl ExecutionSummary {
    /// Reconstructs the remaining interactive draft after an interrupted commit.
    pub fn retain_pending(&self, edits: &mut Vec<MutationIntent>) {
        if !self.manifest_written {
            return;
        }
        let update = edits
            .iter()
            .any(|edit| matches!(edit, MutationIntent::Sync { update: true }));
        edits.retain_mut(|edit| match edit {
            MutationIntent::UpdateSkills(names) => {
                names.retain(|name| !self.copied_or_updated.contains(name));
                !names.is_empty()
            }
            _ => false,
        });
        edits.push(MutationIntent::Sync { update });
    }
}

/// Outcome of attempting to commit a [`PlannedMutation`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitOutcome {
    Applied(ExecutionSummary),
    HardBlocked(Vec<HardBlocker>),
    NeedsConfirmation {
        plan: Box<PlannedMutation>,
        blockers: Vec<ConfirmableBlocker>,
        revised: bool,
    },
    /// At least one part of the transaction started before an error stopped apply.
    Partial {
        summary: ExecutionSummary,
        pending: Vec<String>,
        error: String,
    },
}

/// Marker error type for deterministic fault injection in concurrency and crash-recovery tests.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InjectedFault(pub String);

impl fmt::Display for InjectedFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "injected fault: {}", self.0)
    }
}

impl std::error::Error for InjectedFault {}

/// Deterministic fault-injection hooks for concurrency and crash-recovery tests.
#[doc(hidden)]
pub enum FaultHook {
    None,
    BeforeLockRePreflight(Option<Box<dyn FnOnce() -> Result<()>>>),
    AfterLockedRePreflight(Option<Box<dyn FnOnce() -> Result<()>>>),
    FailManifestWrite,
    FailAfterNthSkill(usize),
    AbortBetweenSwapRenames(String),
    AbortAfterCopySwap(String),
    AbortBeforeDirDelete(String),
    AbortAfterDirDelete(String),
}

/// Clean production entrypoint for committing a planned mutation.
pub fn commit_mutation(
    project_root: &Path,
    catalog: &Catalog,
    plan: &PlannedMutation,
    confirmed: Option<&HashSet<ConfirmableBlocker>>,
    force: bool,
) -> Result<CommitOutcome> {
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let protected = catalog.protected_paths(home.as_deref());
    let mut hook = FaultHook::None;
    commit_mutation_with_hook(
        project_root,
        catalog,
        plan,
        confirmed,
        force,
        &protected,
        &mut hook,
    )
}

/// Commits a planned mutation with explicit `protected` paths and a deterministic [`FaultHook`].
#[doc(hidden)]
pub fn commit_mutation_with_hook(
    project_root: &Path,
    catalog: &Catalog,
    plan: &PlannedMutation,
    confirmed: Option<&HashSet<ConfirmableBlocker>>,
    force: bool,
    protected: &[PathBuf],
    hook: &mut FaultHook,
) -> Result<CommitOutcome> {
    // Phase 2: Gate on Phase 1 blockers with zero disk writes.
    if !plan.hard_blockers.is_empty() {
        return Ok(CommitOutcome::HardBlocked(plan.hard_blockers.clone()));
    }

    if !force && !plan.confirmable_blockers.is_empty() {
        let current_set: HashSet<_> = plan.confirmable_blockers.iter().cloned().collect();
        let all_confirmed = confirmed.is_some_and(|c| current_set.is_subset(c));
        if !all_confirmed {
            return Ok(CommitOutcome::NeedsConfirmation {
                plan: Box::new(plan.clone()),
                blockers: plan.confirmable_blockers.clone(),
                revised: false,
            });
        }
    }

    // Fast path for clean no-op mutations with no leftover pending cleanup and no fault hooks:
    // avoid creating .agent-env.lock on untouched workspaces.
    if !plan.has_changes()
        && matches!(hook, FaultHook::None)
        && !crate::project_state::recovery_pending(project_root)
    {
        let current = plan_mutation_with_protected(project_root, catalog, &plan.intent, protected)?;
        if !current.has_changes()
            && current.hard_blockers.is_empty()
            && current.confirmable_blockers.is_empty()
            && current.pending_cleanup_count == 0
            && current.toml_snapshot == plan.toml_snapshot
            && current.ledger_snapshot == plan.ledger_snapshot
            && current.mcp == plan.mcp
        {
            return Ok(CommitOutcome::Applied(ExecutionSummary {
                warnings: current.warnings,
                ..ExecutionSummary::default()
            }));
        }
    }

    // Optional hook simulating concurrent disk edits before lock acquisition in Phase 3a.
    if let FaultHook::BeforeLockRePreflight(cb) = hook
        && let Some(func) = cb.take()
    {
        func()?;
    }

    // Phase 3a: Acquire advisory ProjectLock, verify snapshots, and re-run full preflight.
    let lock = match ProjectLock::try_acquire(project_root, protected)? {
        LockOutcome::Acquired(l) => l,
        LockOutcome::Blocked(hb) => return Ok(CommitOutcome::HardBlocked(vec![hb])),
    };

    let toml_path = Manifest::path_in(project_root);
    if config::snapshot_hash(&toml_path)? != plan.toml_snapshot {
        return Ok(CommitOutcome::HardBlocked(vec![
            HardBlocker::stale_snapshot(".agent-env.toml"),
        ]));
    }
    if StateLedger::read_snapshot(project_root, protected)?.1 != plan.ledger_snapshot {
        return Ok(CommitOutcome::HardBlocked(vec![
            HardBlocker::stale_snapshot(ProjectLock::REL_PATH),
        ]));
    }

    let refreshed_plan =
        plan_mutation_with_protected(project_root, catalog, &plan.intent, protected)?;
    if !refreshed_plan.hard_blockers.is_empty() {
        return Ok(CommitOutcome::HardBlocked(refreshed_plan.hard_blockers));
    }

    if let MutationIntent::Select { registry_path, .. } = &plan.intent
        && plan.target_manifest != refreshed_plan.target_manifest
    {
        return Ok(CommitOutcome::HardBlocked(vec![
            HardBlocker::stale_snapshot(registry_path.display()),
        ]));
    }

    if plan
        .mcp
        .as_ref()
        .map(|plan| (&plan.files, plan.state_snapshot))
        != refreshed_plan
            .mcp
            .as_ref()
            .map(|plan| (&plan.files, plan.state_snapshot))
    {
        let blockers = refreshed_plan.confirmable_blockers.clone();
        return Ok(CommitOutcome::NeedsConfirmation {
            plan: Box::new(refreshed_plan),
            blockers,
            revised: true,
        });
    }

    if !force && !refreshed_plan.confirmable_blockers.is_empty() {
        let current_set: HashSet<_> = refreshed_plan
            .confirmable_blockers
            .iter()
            .cloned()
            .collect();
        let subset_ok = confirmed.is_some_and(|c| current_set.is_subset(c));
        if !subset_ok {
            let blockers = refreshed_plan.confirmable_blockers.clone();
            return Ok(CommitOutcome::NeedsConfirmation {
                plan: Box::new(refreshed_plan),
                blockers,
                revised: true,
            });
        }
    }

    if let FaultHook::AfterLockedRePreflight(callback) = hook
        && let Some(callback) = callback.take()
    {
        callback()?;
    }

    crate::project_state::recover(&lock, protected)?;
    let mut progress = ApplyProgress::default();
    progress
        .summary
        .warnings
        .clone_from(&refreshed_plan.warnings);

    // Phase 3b: Write .agent-env.toml atomically FIRST.
    if refreshed_plan.manifest_changed {
        if matches!(hook, FaultHook::FailManifestWrite) {
            return Err(anyhow::Error::new(InjectedFault(
                "FailManifestWrite".to_string(),
            )));
        }
        refreshed_plan
            .target_manifest
            .save(project_root, protected)?;
        progress.summary.manifest_written = true;
    }
    let remaining = apply_deployments(
        project_root,
        protected,
        &refreshed_plan,
        &lock,
        if force || confirmed.is_some() {
            crate::mcp::exec::Approval::Confirmed
        } else {
            crate::mcp::exec::Approval::None
        },
        hook,
        &mut progress,
    );
    match remaining {
        Ok(ApplyOutcome::Applied) => Ok(CommitOutcome::Applied(progress.summary)),
        Ok(ApplyOutcome::Blocked(blocker)) => {
            if refreshed_plan.mcp.is_some() {
                let pending = progress.pending(&refreshed_plan);
                Ok(CommitOutcome::Partial {
                    summary: progress.summary,
                    pending,
                    error: blocker.to_string(),
                })
            } else {
                Ok(CommitOutcome::HardBlocked(vec![blocker]))
            }
        }
        Err(error) if refreshed_plan.mcp.is_some() => {
            let pending = progress.pending(&refreshed_plan);
            Ok(CommitOutcome::Partial {
                summary: progress.summary,
                pending,
                error: format!("{error:#}"),
            })
        }
        Err(error) => Err(error),
    }
}

enum ApplyOutcome {
    Applied,
    Blocked(HardBlocker),
}

#[derive(Default)]
struct ApplyProgress {
    summary: ExecutionSummary,
    skill_cleanup_done: bool,
    skills_done: usize,
    mcp_done: bool,
}

impl ApplyProgress {
    fn pending(&self, plan: &PlannedMutation) -> Vec<String> {
        let mut pending = Vec::new();
        if !self.skill_cleanup_done && plan.pending_cleanup_count > 0 {
            pending.push("Recover pending skill cleanup".to_string());
        }
        pending.extend(
            plan.skill_ops[self.skills_done..]
                .iter()
                .map(|op| format!("Reconcile skill '{}'", op.skill)),
        );
        if !self.mcp_done
            && let Some(mcp) = &plan.mcp
        {
            for file in &mcp.files {
                for action in &file.actions {
                    if !self
                        .summary
                        .mcp_actions
                        .iter()
                        .any(|(target, done)| *target == file.target && done == action)
                    {
                        pending.push(format!(
                            "{} '{}' at {}",
                            action.kind,
                            action.server,
                            file.target.relative_path()
                        ));
                    }
                }
                if file.pending && file.actions.is_empty() {
                    pending.push(format!(
                        "Recover MCP file at {}",
                        file.target.relative_path()
                    ));
                }
            }
        }
        if plan.gitignore_plan != GitignorePlan::None {
            pending.push("Reconcile the managed .gitignore block".to_string());
        }
        pending
    }
}

fn apply_deployments(
    project_root: &Path,
    protected: &[PathBuf],
    refreshed_plan: &PlannedMutation,
    lock: &ProjectLock,
    approval: crate::mcp::exec::Approval,
    hook: &FaultHook,
    progress: &mut ApplyProgress,
) -> Result<ApplyOutcome> {
    if refreshed_plan
        .mcp
        .as_ref()
        .is_some_and(crate::mcp::plan::Plan::has_changes)
    {
        crate::mcp::exec::sync_directory(project_root)?;
    }

    // Phase 3c: Recover skill cleanup and deploy skills only for skill-inclusive actions.
    let canonical_root = canonicalize_project_root(project_root)?;
    let mut ledger = StateLedger::load(project_root)?;
    let summary = &mut progress.summary;
    if !matches!(
        refreshed_plan.intent,
        MutationIntent::DisableMissingMcp { .. }
    ) {
        if !ledger.pending_cleanup.is_empty() {
            if let Some(blocker) =
                cleanup_recorded_entries(project_root, &ledger.pending_cleanup, protected)?
            {
                return Ok(ApplyOutcome::Blocked(blocker));
            }
            ledger.pending_cleanup.clear();
            ledger.save(lock, protected)?;
        }
        progress.skill_cleanup_done = true;

        for (idx, op) in refreshed_plan.skill_ops.iter().enumerate() {
            execute_skill_op(
                &canonical_root,
                protected,
                lock,
                op,
                &mut ledger,
                summary,
                hook,
            )?;
            progress.skills_done = idx + 1;

            if let FaultHook::FailAfterNthSkill(n) = hook
                && idx + 1 == *n
            {
                return Err(anyhow::Error::new(InjectedFault(format!(
                    "FailAfterNthSkill({n})"
                ))));
            }
        }
    }

    if let Some(mcp_plan) = &refreshed_plan.mcp {
        if mcp_plan.has_changes() && refreshed_plan.gitignore_plan == GitignorePlan::Sync {
            let entries = crate::git::mcp_ignore_entries(project_root, protected)?;
            let result = sync_gitignore(project_root, &entries, protected)?;
            summary.gitignore_updated |= result.changed;
        }
        let outcome =
            crate::mcp::exec::apply_locked(project_root, protected, mcp_plan, approval, lock);
        summary.mcp_actions = outcome.completed;
        summary.warnings.extend(
            outcome
                .abandoned
                .iter()
                .map(|path| format!("unverified MCP staging file left at '{}'", path.display())),
        );
        if let Some(error) = outcome.failure {
            return Err(error);
        }
    }
    progress.mcp_done = true;

    // Managed .gitignore sync/removal.
    match refreshed_plan.gitignore_plan {
        GitignorePlan::None => {}
        GitignorePlan::Remove => {
            summary.gitignore_removed = remove_gitignore_block(project_root, protected)?;
        }
        GitignorePlan::Sync => {
            let entries = compute_managed_ignore_entries(
                project_root,
                &refreshed_plan.target_state.effective_enabled,
                &refreshed_plan.target_state.active_target_dirs,
                &ledger,
                lock.path().is_file(),
            );
            let out = sync_gitignore(project_root, &entries, protected)?;
            summary.gitignore_updated |= out.changed;
            summary.gitignore_removed = out.removed_block;
            if !out.tracked_paths.is_empty() {
                summary.warnings.push(format!(
                    "Managed paths already tracked by Git remain in the index until manually untracked (agent-env never runs git rm --cached): {}",
                    out.tracked_paths.join(", ")
                ));
            }
        }
    }

    Ok(ApplyOutcome::Applied)
}

fn execute_skill_op(
    canonical_root: &Path,
    protected: &[PathBuf],
    lock: &ProjectLock,
    op: &PlannedSkillOp,
    ledger: &mut StateLedger,
    summary: &mut ExecutionSummary,
    hook: &FaultHook,
) -> Result<()> {
    let project_root = canonical_root;
    let canonical_dest = project_root.join(".agents/skills").join(&op.skill);

    match &op.kind {
        SkillOpKind::GuardedRemove {
            on_disk,
            links_to_unlink,
        } => {
            // 1. Unlink managed symlinks first so agents never observe half-deleted targets.
            for rel in links_to_unlink {
                unlink_if_managed(project_root, canonical_root, protected, rel, &op.skill)?;
            }

            // 2. Delete canonical skill directory via recorded PendingCleanup if present.
            if *on_disk {
                if matches!(hook, FaultHook::AbortBeforeDirDelete(s) if s == &op.skill) {
                    return Err(anyhow::Error::new(InjectedFault(format!(
                        "AbortBeforeDirDelete({})",
                        op.skill
                    ))));
                }

                let del_rec = PendingCleanup::new(CleanupOp::Del, &op.skill);
                ledger.pending_cleanup.push(del_rec.clone());
                ledger.save(lock, protected)?;

                remove_dir_atomic(project_root, &canonical_dest, &del_rec, protected)?;

                ledger.pending_cleanup.retain(|r| r != &del_rec);

                if matches!(hook, FaultHook::AbortAfterDirDelete(s) if s == &op.skill) {
                    ledger.save(lock, protected)?;
                    return Err(anyhow::Error::new(InjectedFault(format!(
                        "AbortAfterDirDelete({})",
                        op.skill
                    ))));
                }
            }

            // 3. Remove skill from ledger.deployed only after directory is gone.
            ledger.deployed.remove(&op.skill);
            ledger.save(lock, protected)?;
            summary.removed.push(op.skill.clone());
        }
        SkillOpKind::UnlinkDanglingOnly { links_to_unlink } => {
            for rel in links_to_unlink {
                unlink_if_managed(project_root, canonical_root, protected, rel, &op.skill)?;
            }
            summary.unlinked_dangling.push(op.skill.clone());
        }
        SkillOpKind::CopyAndRecord {
            src_dir,
            central_hash,
        } => {
            let (tmp_rec, old_rec) = PendingCleanup::new_pair(&op.skill);
            ledger.pending_cleanup.push(tmp_rec.clone());
            ledger.pending_cleanup.push(old_rec.clone());
            ledger.save(lock, protected)?;

            copy_skill_staged_with_hook(
                project_root,
                src_dir,
                &canonical_dest,
                &tmp_rec,
                &old_rec,
                protected,
                || {
                    if matches!(hook, FaultHook::AbortBetweenSwapRenames(s) if s == &op.skill) {
                        return Err(anyhow::Error::new(InjectedFault(format!(
                            "AbortBetweenSwapRenames({})",
                            op.skill
                        ))));
                    }
                    Ok(())
                },
            )?;

            if matches!(hook, FaultHook::AbortAfterCopySwap(s) if s == &op.skill) {
                return Err(anyhow::Error::new(InjectedFault(format!(
                    "AbortAfterCopySwap({})",
                    op.skill
                ))));
            }

            reconcile_symlinks(project_root, canonical_root, protected, op, &canonical_dest)?;

            ledger
                .pending_cleanup
                .retain(|r| r != &tmp_rec && r != &old_rec);
            ledger.deployed.insert(
                op.skill.clone(),
                DeployedSkill {
                    content_hash: central_hash.clone(),
                    deployed_at: now_utc_rfc3339(),
                    links: op.desired_links.iter().cloned().collect(),
                },
            );
            ledger.save(lock, protected)?;
            summary.copied_or_updated.push(op.skill.clone());
        }
        SkillOpKind::AdoptAndRecord { central_hash } => {
            reconcile_symlinks(project_root, canonical_root, protected, op, &canonical_dest)?;
            ledger.deployed.insert(
                op.skill.clone(),
                DeployedSkill {
                    content_hash: central_hash.clone(),
                    deployed_at: now_utc_rfc3339(),
                    links: op.desired_links.iter().cloned().collect(),
                },
            );
            ledger.save(lock, protected)?;
            summary.adopted.push(op.skill.clone());
        }
        SkillOpKind::RepairHashAndLinks { central_hash } => {
            reconcile_symlinks(project_root, canonical_root, protected, op, &canonical_dest)?;
            ledger.deployed.insert(
                op.skill.clone(),
                DeployedSkill {
                    content_hash: central_hash.clone(),
                    deployed_at: now_utc_rfc3339(),
                    links: op.desired_links.iter().cloned().collect(),
                },
            );
            ledger.save(lock, protected)?;
            summary.repaired_links.push(op.skill.clone());
        }
        SkillOpKind::ReconcileLinksOnly => {
            reconcile_symlinks(project_root, canonical_root, protected, op, &canonical_dest)?;
            if let Some(entry) = ledger.deployed.get_mut(&op.skill) {
                // Intentionally preserve content_hash and deployed_at on link-only reconciliation.
                entry.links = op.desired_links.iter().cloned().collect();
            }
            ledger.save(lock, protected)?;
            summary.repaired_links.push(op.skill.clone());
        }
    }

    Ok(())
}

fn unlink_if_managed(
    project_root: &Path,
    canonical_root: &Path,
    protected: &[PathBuf],
    rel_link: &str,
    skill: &str,
) -> Result<()> {
    let abs = project_root.join(rel_link);
    check_containment(&abs, canonical_root, protected).map_err(|b| anyhow!("{b}"))?;
    if is_managed_symlink(&abs, project_root, skill)? {
        fs::remove_file(&abs)
            .with_context(|| format!("removing managed symlink '{}'", abs.display()))?;
    }
    Ok(())
}

fn reconcile_symlinks(
    project_root: &Path,
    canonical_root: &Path,
    protected: &[PathBuf],
    op: &PlannedSkillOp,
    canonical_dest: &Path,
) -> Result<()> {
    for old_rel in &op.obsolete_links {
        unlink_if_managed(project_root, canonical_root, protected, old_rel, &op.skill)?;
    }

    for des_rel in &op.desired_links {
        let abs = project_root.join(des_rel);
        check_containment(&abs, canonical_root, protected).map_err(|b| anyhow!("{b}"))?;
        if let Some(parent) = abs.parent() {
            ensure_dir_contained(parent, canonical_root, protected)?;
        }

        match fs::symlink_metadata(&abs) {
            Ok(meta) => {
                if is_managed_symlink(&abs, project_root, &op.skill)? {
                    continue;
                }
                if op.foreign_links_to_replace.contains(des_rel) {
                    if meta.is_dir() && !meta.file_type().is_symlink() {
                        fs::remove_dir_all(&abs).with_context(|| {
                            format!("replacing foreign directory '{}'", abs.display())
                        })?;
                    } else {
                        fs::remove_file(&abs).with_context(|| {
                            format!("replacing foreign entry '{}'", abs.display())
                        })?;
                    }
                    let target = relative_symlink_target(&abs, canonical_dest);
                    symlink(&target, &abs)
                        .with_context(|| format!("creating symlink '{}'", abs.display()))?;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let target = relative_symlink_target(&abs, canonical_dest);
                symlink(&target, &abs)
                    .with_context(|| format!("creating symlink '{}'", abs.display()))?;
            }
            Err(e) => {
                return Err(e).with_context(|| format!("inspecting symlink '{}'", abs.display()));
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::path::Path;

    use tempfile::TempDir;

    use crate::blocker::ConfirmableBlocker;
    use crate::config::Manifest;
    use crate::engine::plan::{MutationIntent, plan_mutation_with_protected};
    use crate::engine::state::{SkillStatus, evaluate_project};
    use crate::fs_ops::LockOutcome;

    use super::InjectedFault;
    use crate::fs_ops::ProjectLock;
    use crate::ledger::StateLedger;
    use crate::skills_manager::{AgentInfo, Catalog, SkillInfo};

    use super::{CommitOutcome, FaultHook, commit_mutation_with_hook};

    fn make_catalog(lib: &Path) -> Catalog {
        let make = |name: &str, body: &str| {
            let dir = lib.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("SKILL.md"), body).unwrap();
            SkillInfo {
                id: format!("id-{name}"),
                name: name.into(),
                description: None,
                path: dir,
                enabled: true,
                tags: vec![],
                source_type: None,
                source_ref: None,
                preset_ids: vec![],
                presets: vec![],
                deployed_to: vec![],
            }
        };
        Catalog {
            agents: vec![
                AgentInfo {
                    key: "codex".into(),
                    display_name: "Codex".into(),
                    installed: true,
                    enabled: true,
                    skills_dir: None,
                    project_relative_skills_dir: Some(".codex/skills".into()),
                    is_custom: false,
                    category: None,
                },
                AgentInfo {
                    key: "claude_code".into(),
                    display_name: "Claude Code".into(),
                    installed: true,
                    enabled: true,
                    skills_dir: None,
                    project_relative_skills_dir: Some(".claude/skills".into()),
                    is_custom: false,
                    category: None,
                },
            ],
            presets: vec![],
            skills: vec![make("skill-a", "# A v1\n"), make("skill-b", "# B v1\n")],
        }
    }

    #[test]
    fn crash_recovery_matrix_manifest_fail_mid_batch_and_mid_swap() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();
        let catalog = make_catalog(&lib);

        // Row 1: FailManifestWrite -> zero writes
        let plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::EnableSkills(vec!["skill-a".into(), "skill-b".into()]),
            &[],
        )
        .unwrap();
        let err = commit_mutation_with_hook(
            &proj,
            &catalog,
            &plan,
            None,
            false,
            &[],
            &mut FaultHook::FailManifestWrite,
        )
        .unwrap_err();
        assert!(err.is::<InjectedFault>());
        assert!(!Manifest::path_in(&proj).exists());
        assert!(!proj.join(".agents/skills/skill-a").exists());

        // Row 2: FailAfterNthSkill(1) -> manifest has both, skill-a deployed, skill-b NeedRepair; sync converges
        let err = commit_mutation_with_hook(
            &proj,
            &catalog,
            &plan,
            None,
            false,
            &[],
            &mut FaultHook::FailAfterNthSkill(1),
        )
        .unwrap_err();
        assert!(err.is::<InjectedFault>());
        assert!(proj.join(".agents/skills/skill-a").exists());
        assert!(!proj.join(".agents/skills/skill-b").exists());

        let sync_plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::Sync { update: false },
            &[],
        )
        .unwrap();
        let out = commit_mutation_with_hook(
            &proj,
            &catalog,
            &sync_plan,
            None,
            false,
            &[],
            &mut FaultHook::None,
        )
        .unwrap();
        assert!(matches!(out, CommitOutcome::Applied(_)));
        assert!(proj.join(".agents/skills/skill-b").exists());

        // Update library v2 for skill-a and skill-b
        fs::write(lib.join("skill-a/SKILL.md"), "# A v2\n").unwrap();
        fs::write(lib.join("skill-b/SKILL.md"), "# B v2\n").unwrap();

        // Create unrelated user-authored .old-review-notes/ that MUST survive recovery cleanup
        let notes = proj.join(".agents/skills/.old-review-notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("SKILL.md"), "# Keep me!\n").unwrap();

        // Row 3 (mid-swap): AbortBetweenSwapRenames("skill-a")
        let upd_plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::Sync { update: true },
            &[],
        )
        .unwrap();
        let err = commit_mutation_with_hook(
            &proj,
            &catalog,
            &upd_plan,
            None,
            false,
            &[],
            &mut FaultHook::AbortBetweenSwapRenames("skill-a".into()),
        )
        .unwrap_err();
        assert!(err.is::<InjectedFault>());
        assert!(!proj.join(".agents/skills/skill-a").exists());

        // skill-a is NeedRepair (!on_disk) and skill-b is still Outdated
        let st_mid = evaluate_project(
            &proj,
            &catalog,
            &Manifest::load(&proj).unwrap(),
            &StateLedger::load(&proj).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            st_mid.skills["skill-a"].status,
            SkillStatus::EnabledNeedRepair(_)
        ));
        assert_eq!(
            st_mid.skills["skill-b"].status,
            SkillStatus::EnabledOutdated
        );

        // Plain `sync` recovers skill-a, cleans recorded staging dirs, preserves .old-review-notes,
        // and intentionally leaves Outdated skill-b untouched!
        let sync_rec = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::Sync { update: false },
            &[],
        )
        .unwrap();
        commit_mutation_with_hook(
            &proj,
            &catalog,
            &sync_rec,
            None,
            false,
            &[],
            &mut FaultHook::None,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(proj.join(".agents/skills/skill-a/SKILL.md")).unwrap(),
            "# A v2\n"
        );
        assert_eq!(
            fs::read_to_string(proj.join(".agents/skills/skill-b/SKILL.md")).unwrap(),
            "# B v1\n"
        );
        assert!(notes.join("SKILL.md").exists());
        assert!(StateLedger::load(&proj).unwrap().pending_cleanup.is_empty());

        // Row 4: AbortAfterCopySwap on skill-b -> NeedRepair (LedgerHashRepair) without --force
        let upd_b = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::UpdateSkills(vec!["skill-b".into()]),
            &[],
        )
        .unwrap();
        let err = commit_mutation_with_hook(
            &proj,
            &catalog,
            &upd_b,
            None,
            false,
            &[],
            &mut FaultHook::AbortAfterCopySwap("skill-b".into()),
        )
        .unwrap_err();
        assert!(err.is::<InjectedFault>());
        let st_after_swap = evaluate_project(
            &proj,
            &catalog,
            &Manifest::load(&proj).unwrap(),
            &StateLedger::load(&proj).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            st_after_swap.skills["skill-b"].status,
            SkillStatus::EnabledNeedRepair(_)
        ));

        // Plain sync repairs ledger hash without --force
        let rep_plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::Sync { update: false },
            &[],
        )
        .unwrap();
        commit_mutation_with_hook(
            &proj,
            &catalog,
            &rep_plan,
            None,
            false,
            &[],
            &mut FaultHook::None,
        )
        .unwrap();

        // Row 5: AbortBeforeDirDelete & AbortAfterDirDelete during disable
        let dis_a = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::DisableSkills(vec!["skill-a".into()]),
            &[],
        )
        .unwrap();
        let err = commit_mutation_with_hook(
            &proj,
            &catalog,
            &dis_a,
            None,
            false,
            &[],
            &mut FaultHook::AbortBeforeDirDelete("skill-a".into()),
        )
        .unwrap_err();
        assert!(err.is::<InjectedFault>());
        assert!(proj.join(".agents/skills/skill-a").exists());
        assert!(
            StateLedger::load(&proj)
                .unwrap()
                .deployed
                .contains_key("skill-a")
        );

        // Retry disable and abort AFTER dir delete (before ledger delete)
        let dis_a_retry = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::DisableSkills(vec!["skill-a".into()]),
            &[],
        )
        .unwrap();
        let err = commit_mutation_with_hook(
            &proj,
            &catalog,
            &dis_a_retry,
            None,
            false,
            &[],
            &mut FaultHook::AbortAfterDirDelete("skill-a".into()),
        )
        .unwrap_err();
        assert!(err.is::<InjectedFault>());
        assert!(!proj.join(".agents/skills/skill-a").exists());
        assert!(
            StateLedger::load(&proj)
                .unwrap()
                .deployed
                .contains_key("skill-a")
        );

        // Sync cleans up orphaned ledger entry cleanly
        let sync_clean = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::Sync { update: false },
            &[],
        )
        .unwrap();
        commit_mutation_with_hook(
            &proj,
            &catalog,
            &sync_clean,
            None,
            false,
            &[],
            &mut FaultHook::None,
        )
        .unwrap();
        assert!(
            !StateLedger::load(&proj)
                .unwrap()
                .deployed
                .contains_key("skill-a")
        );
    }

    #[test]
    fn link_only_repair_preserves_content_hash_and_re_preflight_catches_concurrent_edits() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();
        let catalog = make_catalog(&lib);

        // Deploy skill-a with codex and claude_code active
        let plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::EnableSkills(vec!["skill-a".into()]),
            &[],
        )
        .unwrap();
        commit_mutation_with_hook(
            &proj,
            &catalog,
            &plan,
            None,
            false,
            &[],
            &mut FaultHook::None,
        )
        .unwrap();

        let original_entry = StateLedger::load(&proj).unwrap().deployed["skill-a"].clone();

        // Make skill-a Outdated in central library, and remove claude_code symlink so link-only repair triggers
        fs::write(lib.join("skill-a/SKILL.md"), "# A v2\n").unwrap();
        fs::remove_file(proj.join(".claude/skills/skill-a")).unwrap();

        let link_plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::Sync { update: false },
            &[],
        )
        .unwrap();
        commit_mutation_with_hook(
            &proj,
            &catalog,
            &link_plan,
            None,
            false,
            &[],
            &mut FaultHook::None,
        )
        .unwrap();

        let after_entry = StateLedger::load(&proj).unwrap().deployed["skill-a"].clone();
        assert_eq!(after_entry.content_hash, original_entry.content_hash);
        assert_eq!(after_entry.deployed_at, original_entry.deployed_at);
        assert!(proj.join(".claude/skills/skill-a").is_symlink());

        // Locally modify skill-a and test Phase 3a revised confirmation when hash changes during dialog
        fs::write(proj.join(".agents/skills/skill-a/SKILL.md"), "# Edit 1\n").unwrap();
        let upd_plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::UpdateSkills(vec!["skill-a".into()]),
            &[],
        )
        .unwrap();
        let confirmed: HashSet<ConfirmableBlocker> =
            upd_plan.confirmable_blockers.iter().cloned().collect();
        assert_eq!(confirmed.len(), 1);

        let skill_md_path = proj.join(".agents/skills/skill-a/SKILL.md");
        let outcome = commit_mutation_with_hook(
            &proj,
            &catalog,
            &upd_plan,
            Some(&confirmed),
            false,
            &[],
            &mut FaultHook::BeforeLockRePreflight(Some(Box::new(move || {
                fs::write(&skill_md_path, "# Edit 2 while dialog open!\n").unwrap();
                Ok(())
            }))),
        )
        .unwrap();

        match outcome {
            CommitOutcome::NeedsConfirmation {
                revised, blockers, ..
            } => {
                assert!(revised);
                assert_eq!(blockers.len(), 1);
            }
            other => panic!("expected revised NeedsConfirmation, got {other:?}"),
        }

        // Lock contention returns HardBlocked
        let LockOutcome::Acquired(_held) = ProjectLock::try_acquire(&proj, &[]).unwrap() else {
            panic!("expected lock acquisition");
        };
        let dis_plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::DisableSkills(vec!["skill-a".into()]),
            &[],
        )
        .unwrap();
        let locked_out = commit_mutation_with_hook(
            &proj,
            &catalog,
            &dis_plan,
            None,
            true,
            &[],
            &mut FaultHook::None,
        )
        .unwrap();
        assert!(matches!(
            locked_out,
            CommitOutcome::HardBlocked(ref v)
                if v.len() == 1 && v[0].to_string().contains("is held by another agent-env process")
        ));
    }
}
