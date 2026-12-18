//! Phase 1 lock-free mutation planner, toggle set-algebra, and preflight blocker collection.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::ResourceKind;
use crate::blocker::{ConfirmableBlocker, HardBlocker};
use crate::fs_ops::{
    canonicalize_project_root, check_containment, is_managed_symlink, validate_relative_path,
    validate_skill_name,
};
use crate::hash::hash_skill_dir;
use crate::project::edit::{Edit, EditContext, EditOutcome, Refresh, Request, apply_request};
use crate::project::git::has_managed_gitignore_block;
use crate::project::ledger::StateLedger;
use crate::project::manifest::Manifest;
use crate::project::state::{
    EvaluatedSkill, ProjectState, RepairReason, SkillStatus, evaluate_project,
};
use crate::registry;
use crate::registry::Registry;

/// Concrete per-skill operation to execute in Phase 3c.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillOpKind {
    CopyAndRecord {
        src_dir: PathBuf,
        central_hash: String,
    },
    AdoptAndRecord {
        central_hash: String,
    },
    RepairHashAndLinks {
        central_hash: String,
    },
    ReconcileLinksOnly,
    GuardedRemove {
        on_disk: bool,
        links_to_unlink: BTreeSet<String>,
    },
    UnlinkDanglingOnly {
        links_to_unlink: BTreeSet<String>,
    },
}

/// Planned per-skill mutation step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedSkillOp {
    pub skill: String,
    pub kind: SkillOpKind,
    pub desired_links: BTreeSet<String>,
    pub obsolete_links: BTreeSet<String>,
    pub foreign_links_to_replace: BTreeSet<String>,
}

/// Planned `.gitignore` action at the end of Phase 3c.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitignorePlan {
    None,
    Sync,
    Remove,
}

/// Complete Phase 1 plan, and collected blockers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedMutation {
    pub request: Request,
    pub registry_path: Option<PathBuf>,
    pub initial_manifest: Manifest,
    pub initial_state: ProjectState,
    pub target_manifest: Manifest,
    pub manifest_changed: bool,
    pub target_state: ProjectState,
    pub skill_ops: Vec<PlannedSkillOp>,
    pub gitignore_plan: GitignorePlan,
    pub hard_blockers: Vec<HardBlocker>,
    pub confirmable_blockers: Vec<ConfirmableBlocker>,
    pub warnings: Vec<String>,
    pub mcp: Option<crate::project::mcp::plan::Plan>,
}

impl PlannedMutation {
    pub fn creates_manifest(&self) -> bool {
        self.confirmable_blockers
            .iter()
            .any(|b| matches!(b, ConfirmableBlocker::CreateManifest { .. }))
    }

    /// Returns `true` if any operation in the plan mutates disk state.
    pub fn has_changes(&self) -> bool {
        self.manifest_changed
            || !self.skill_ops.is_empty()
            || self.gitignore_plan != GitignorePlan::None
            || self
                .mcp
                .as_ref()
                .is_some_and(crate::project::mcp::plan::Plan::has_changes)
    }
}

/// Plans a mutation purely in memory with zero disk writes (Phase 1).
pub fn plan_mutation(
    project_root: &Path,
    catalog: &Registry,
    request: &Request,
) -> Result<PlannedMutation> {
    let protected = catalog.default_protected_paths();
    let registry = registry::default_dir().ok();
    plan_mutation_with_registry_and_protected(
        project_root,
        catalog,
        request,
        registry.as_deref(),
        &protected,
    )
}

/// Pure testable variant of [`plan_mutation`] with explicit protected paths and no MCP registry.
pub fn plan_mutation_with_protected(
    project_root: &Path,
    catalog: &Registry,
    request: &Request,
    protected: &[PathBuf],
) -> Result<PlannedMutation> {
    plan_mutation_with_registry_and_protected(project_root, catalog, request, None, protected)
}

/// Plans a [`Request`] against an explicit optional MCP registry directory and protected paths.
pub fn plan_mutation_with_registry_and_protected(
    project_root: &Path,
    catalog: &Registry,
    request: &Request,
    registry: Option<&Path>,
    protected: &[PathBuf],
) -> Result<PlannedMutation> {
    let snapshot = ProjectSnapshot::load(project_root, catalog, registry, protected)?;
    snapshot.plan(catalog, request, protected)
}

/// Observations shared by both interactive frontends until an explicit reload.
pub struct ProjectSnapshot {
    pub(super) manifest: Manifest,
    pub(super) state: ProjectState,
    ledger: StateLedger,
    pub(super) manifest_exists: bool,
    native: Option<(PathBuf, crate::project::mcp::plan::Snapshot)>,
}

impl ProjectSnapshot {
    pub fn load(
        root: &Path,
        catalog: &Registry,
        registry: Option<&Path>,
        protected: &[PathBuf],
    ) -> Result<Self> {
        Self::from_inputs(
            root,
            catalog,
            registry.map(|path| (path, registry::RegistryLoad::read(path))),
            protected,
        )
    }

    pub(super) fn from_inputs(
        root: &Path,
        catalog: &Registry,
        registry: Option<(&Path, registry::RegistryLoad)>,
        protected: &[PathBuf],
    ) -> Result<Self> {
        let existing = Manifest::load_existing(root)?;
        let manifest_exists = existing.is_some();
        let manifest = existing.unwrap_or_else(|| Manifest::new(catalog.installed_agents.clone()));
        let super::ledger::DeploymentState {
            skills: ledger,
            mcp,
            ..
        } = super::ledger::DeploymentState::load(root, protected)?;
        let native = registry.map(|(path, definitions)| {
            (
                path.to_owned(),
                crate::project::mcp::plan::Snapshot::load(root, definitions, protected, mcp),
            )
        });
        let state = evaluate_project(
            root,
            catalog,
            native.as_ref().and_then(|(_, n)| n.registry.registry()),
            &manifest,
            &ledger,
        )?;
        Ok(Self {
            manifest,
            state,
            ledger,
            manifest_exists,
            native,
        })
    }

    pub fn registry(&self) -> Option<&registry::RegistryLoad> {
        self.native.as_ref().map(|(_, n)| &n.registry)
    }

    pub fn owned_mcp_keys(&self) -> BTreeSet<String> {
        self.native
            .as_ref()
            .map_or_else(BTreeSet::new, |(_, n)| n.owned_keys())
    }

    /// Evaluate deployment status without requesting any selection changes.
    pub fn status(&self, catalog: &Registry, protected: &[PathBuf]) -> Result<PlannedMutation> {
        self.plan(catalog, &Request::sync(), protected)
    }

    /// Plan a [`Request`] against the open snapshot.
    pub fn plan(
        &self,
        catalog: &Registry,
        request: &Request,
        protected: &[PathBuf],
    ) -> Result<PlannedMutation> {
        plan_request(self, catalog, request, protected)
    }
}

impl PlannedSkillOp {
    fn for_enabled(skill: &EvaluatedSkill, kind: SkillOpKind) -> Self {
        Self {
            skill: skill.name.clone(),
            kind,
            desired_links: skill.desired_links.clone(),
            obsolete_links: skill.obsolete_links.iter().cloned().collect(),
            foreign_links_to_replace: skill.foreign_links.iter().cloned().collect(),
        }
    }

    fn without_enabled_links(skill: String, kind: SkillOpKind) -> Self {
        Self {
            skill,
            kind,
            desired_links: BTreeSet::new(),
            obsolete_links: BTreeSet::new(),
            foreign_links_to_replace: BTreeSet::new(),
        }
    }
}

fn push_embedded_git_blocker(
    skill: &EvaluatedSkill,
    canonical_dest: &Path,
    confirmable_blockers: &mut Vec<ConfirmableBlocker>,
) {
    if let Some(git_path) = &skill.embedded_git {
        confirmable_blockers.push(ConfirmableBlocker::EmbeddedGitRepo {
            skill: skill.name.clone(),
            path: canonical_dest.to_path_buf(),
            git_path: git_path.clone(),
        });
    }
}

fn validate_project_paths(
    project_root: &Path,
    canonical_root: &Path,
    ledger: &StateLedger,
    target_state: &ProjectState,
    protected: &[PathBuf],
    hard_blockers: &mut Vec<HardBlocker>,
) {
    for meta_path in [
        Manifest::path_in(project_root),
        StateLedger::path_in(project_root),
        project_root.join(".gitignore"),
    ] {
        if let Err(hb) = check_containment(&meta_path, canonical_root, protected) {
            hard_blockers.push(hb);
        }
    }
    for dir in &target_state.active_target_dirs {
        if let Err(hb) = validate_relative_path(Path::new(dir)) {
            hard_blockers.push(hb);
        }
    }
    for (skill_name, dep) in &ledger.deployed {
        if let Err(hb) = validate_skill_name(skill_name) {
            hard_blockers.push(hb);
        }
        for link in &dep.links {
            if let Err(hb) = validate_relative_path(Path::new(link)) {
                hard_blockers.push(hb);
                continue;
            }
            if let Err(hb) = check_containment(&project_root.join(link), canonical_root, protected)
            {
                hard_blockers.push(hb);
            }
        }
    }
}

#[derive(Default)]
struct Focus {
    skills: BTreeSet<String>,
    mcps: BTreeSet<String>,
}

impl Focus {
    // None means every item can be reviewed.
    fn for_request(
        request: &Request,
        snapshot: &ProjectSnapshot,
        target: &ProjectState,
        manifest: &Manifest,
    ) -> Option<Self> {
        if matches!(request.refresh, Refresh::All)
            || (request.edits.is_empty() && matches!(request.refresh, Refresh::None))
        {
            return None;
        }
        let registry = snapshot
            .registry()
            .and_then(registry::RegistryLoad::registry);
        let mut focus = Self::default();
        let mut include = |kind, name: &str, disabling| match kind {
            ResourceKind::Skill => {
                focus.skills.insert(name.to_owned());
            }
            ResourceKind::McpServer => {
                focus.mcps.insert(name.to_owned());
            }
            ResourceKind::Preset => {
                if let Some((_, preset)) = registry.and_then(|reg| reg.find_preset(name)) {
                    focus.skills.extend(preset.skills.iter().cloned());
                    focus.mcps.extend(preset.mcps.iter().cloned());
                } else if disabling
                    && snapshot.state.any_missing_preset
                    && !target.any_missing_preset
                {
                    focus.skills.extend(
                        snapshot
                            .ledger
                            .deployed
                            .keys()
                            .filter(|id| !target.effective_enabled.contains(*id))
                            .cloned(),
                    );
                    if let Some(reg) = registry {
                        let selected = manifest.mcp_selection(reg);
                        focus
                            .mcps
                            .extend(snapshot.owned_mcp_keys().into_iter().filter(|key| {
                                !selected
                                    .enabled_servers
                                    .iter()
                                    .any(|id| reg.server_key(id) == key)
                            }));
                    }
                }
            }
        };
        for edit in &request.edits {
            match edit {
                Edit::Set {
                    kind,
                    name,
                    enabled,
                } => include(*kind, name, !enabled),
                Edit::Gitignore { .. } => (),
                _ => return None,
            }
        }
        if let Refresh::Items(items) = &request.refresh {
            for (kind, name) in items {
                include(*kind, name, false);
            }
        }
        if let Some(reg) = registry {
            focus.mcps.extend(
                focus
                    .mcps
                    .iter()
                    .map(|id| reg.server_key(id).to_owned())
                    .collect::<Vec<_>>(),
            );
        }
        Some(focus)
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_skill_ops(
    project_root: &Path,
    canonical_root: &Path,
    ledger: &StateLedger,
    target_state: &ProjectState,
    manifest: &Manifest,
    focus: Option<&Focus>,
    options: &EditOutcome,
    protected: &[PathBuf],
    hard_blockers: &mut Vec<HardBlocker>,
    confirmable_blockers: &mut Vec<ConfirmableBlocker>,
    warnings: &mut Vec<String>,
) -> Result<Vec<PlannedSkillOp>> {
    let mut skill_ops = Vec::new();
    let all_eligible_dirs: BTreeSet<String> = target_state
        .agents
        .iter()
        .map(|a| a.target_dir.clone())
        .collect();

    for (name, skill) in &target_state.skills {
        let previous = confirmable_blockers.len();
        let op_count = skill_ops.len();
        if let Err(hb) = validate_skill_name(name) {
            hard_blockers.push(hb);
            continue;
        }
        let canonical_dest = project_root.join(".agents/skills").join(name);

        match &skill.status {
            SkillStatus::MissingFromLibrary => {
                warnings.push(format!(
                    "Skill '{name}' is enabled in manifest but missing from Skills Manager library (preserved)"
                ));
            }
            SkillStatus::EnabledInSync => {}
            SkillStatus::EnabledNeedRepair(reasons) => {
                check_enabled_paths(
                    project_root,
                    canonical_root,
                    protected,
                    &canonical_dest,
                    skill,
                    hard_blockers,
                    confirmable_blockers,
                )?;
                let kind = if reasons.contains(&RepairReason::MissingCanonicalDir) {
                    let lib = skill.catalog_entry.as_ref().expect("in_lib");
                    SkillOpKind::CopyAndRecord {
                        src_dir: lib.path.clone(),
                        central_hash: compute_central_hash(skill, &lib.path)?,
                    }
                } else if reasons.contains(&RepairReason::AdoptFreshClone) {
                    SkillOpKind::AdoptAndRecord {
                        central_hash: skill.central_hash.clone().expect("central_hash"),
                    }
                } else if reasons.contains(&RepairReason::LedgerHashRepair) {
                    SkillOpKind::RepairHashAndLinks {
                        central_hash: skill.central_hash.clone().expect("central_hash"),
                    }
                } else {
                    SkillOpKind::ReconcileLinksOnly
                };
                skill_ops.push(PlannedSkillOp::for_enabled(skill, kind));
            }
            SkillStatus::ConflictUnmanaged => {
                check_enabled_paths(
                    project_root,
                    canonical_root,
                    protected,
                    &canonical_dest,
                    skill,
                    hard_blockers,
                    confirmable_blockers,
                )?;
                confirmable_blockers.push(ConfirmableBlocker::UnmanagedCanonicalCollision {
                    skill: name.clone(),
                    path: canonical_dest.clone(),
                    live_hash: skill.live_hash.clone().unwrap_or_default(),
                });
                push_embedded_git_blocker(skill, &canonical_dest, confirmable_blockers);

                let lib = skill.catalog_entry.as_ref().expect("in_lib");
                let kind = SkillOpKind::CopyAndRecord {
                    src_dir: lib.path.clone(),
                    central_hash: compute_central_hash(skill, &lib.path)?,
                };
                skill_ops.push(PlannedSkillOp::for_enabled(skill, kind));
            }
            SkillStatus::EnabledOutdated | SkillStatus::EnabledModified => {
                let should_update = options.update_all || options.update_skills.contains(name);
                if should_update {
                    check_enabled_paths(
                        project_root,
                        canonical_root,
                        protected,
                        &canonical_dest,
                        skill,
                        hard_blockers,
                        confirmable_blockers,
                    )?;
                    if matches!(skill.status, SkillStatus::EnabledModified) {
                        confirmable_blockers.push(ConfirmableBlocker::LocalEditLoss {
                            skill: name.clone(),
                            path: canonical_dest.clone(),
                            live_hash: skill.live_hash.clone().unwrap_or_default(),
                        });
                    }
                    push_embedded_git_blocker(skill, &canonical_dest, confirmable_blockers);
                    let lib = skill.catalog_entry.as_ref().expect("in_lib");
                    let kind = SkillOpKind::CopyAndRecord {
                        src_dir: lib.path.clone(),
                        central_hash: compute_central_hash(skill, &lib.path)?,
                    };
                    skill_ops.push(PlannedSkillOp::for_enabled(skill, kind));
                } else if skill.links_need_sync() {
                    check_enabled_paths(
                        project_root,
                        canonical_root,
                        protected,
                        &canonical_dest,
                        skill,
                        hard_blockers,
                        confirmable_blockers,
                    )?;
                    skill_ops.push(PlannedSkillOp::for_enabled(
                        skill,
                        SkillOpKind::ReconcileLinksOnly,
                    ));
                }
            }
            SkillStatus::Stale { on_disk } => {
                let explicit_disable = options.explicit_disable_skills.contains(name);
                if super::selection::retain_unresolved(
                    false,
                    target_state.any_missing_preset,
                    explicit_disable || manifest.skills.is_disabled(name),
                ) {
                    warnings.push(format!(
                        "Deferred stale cleanup for '{name}' because enabled preset(s) are missing from catalog"
                    ));
                } else {
                    if let Err(hb) = check_containment(&canonical_dest, canonical_root, protected) {
                        hard_blockers.push(hb);
                    }
                    let mut links_to_unlink = skill.recorded_links.clone();
                    for dir in &target_state.active_target_dirs {
                        let rel = format!("{dir}/{name}");
                        if let Err(hb) =
                            check_containment(&project_root.join(&rel), canonical_root, protected)
                        {
                            hard_blockers.push(hb);
                        }
                        links_to_unlink.insert(rel);
                    }
                    if *on_disk {
                        let live = skill.live_hash.as_deref().unwrap_or("");
                        let dep = skill.deployed_hash.as_deref().unwrap_or("");
                        let matches_central =
                            skill.central_hash.as_deref().is_some_and(|c| c == live);
                        if live != dep && !matches_central {
                            confirmable_blockers.push(ConfirmableBlocker::LocalEditLoss {
                                skill: name.clone(),
                                path: canonical_dest.clone(),
                                live_hash: live.to_string(),
                            });
                        }
                        push_embedded_git_blocker(skill, &canonical_dest, confirmable_blockers);
                    }
                    skill_ops.push(PlannedSkillOp::without_enabled_links(
                        name.clone(),
                        SkillOpKind::GuardedRemove {
                            on_disk: *on_disk,
                            links_to_unlink,
                        },
                    ));
                }
            }
            SkillStatus::DisabledOverride
            | SkillStatus::Unmanaged
            | SkillStatus::GlobalOnly
            | SkillStatus::LibraryOnly => {}
        }
        if confirmable_blockers.len() > previous && focus.is_some_and(|f| !f.skills.contains(name))
        {
            confirmable_blockers.truncate(previous);
            skill_ops.truncate(op_count);
            warnings.push(format!("Deferred skill '{name}': confirmation required"));
        }
    }

    // Disable Branch B dangling managed symlink cleanup for explicitly disabled skills not in ledger.
    for name in &options.explicit_disable_skills {
        if ledger.deployed.contains_key(name)
            || target_state.effective_enabled.contains(name)
            || validate_skill_name(name).is_err()
        {
            continue;
        }
        let mut dangling = BTreeSet::new();
        for dir in &all_eligible_dirs {
            let rel = format!("{dir}/{name}");
            let abs = project_root.join(&rel);
            if let Err(hb) = check_containment(&abs, canonical_root, protected) {
                hard_blockers.push(hb);
                continue;
            }
            if is_managed_symlink(&abs, project_root, name)? {
                dangling.insert(rel);
            }
        }
        if !dangling.is_empty() {
            skill_ops.push(PlannedSkillOp::without_enabled_links(
                name.clone(),
                SkillOpKind::UnlinkDanglingOnly {
                    links_to_unlink: dangling,
                },
            ));
        }
    }

    Ok(skill_ops)
}

fn plan_request(
    snapshot: &ProjectSnapshot,
    catalog: &Registry,
    request: &Request,
    protected: &[PathBuf],
) -> Result<PlannedMutation> {
    let project_root = &snapshot.state.project_root;
    let canonical_root = canonicalize_project_root(project_root)?;
    let ledger = &snapshot.ledger;
    let initial_manifest = &snapshot.manifest;
    let initial_state = &snapshot.state;
    let mut hard_blockers = Vec::new();
    let mut confirmable_blockers = Vec::new();
    let mut warnings = Vec::new();

    let mut target_manifest = initial_manifest.clone();
    let manifest_exists = snapshot.manifest_exists;
    let deployed_skills: BTreeSet<String> = ledger.deployed.keys().cloned().collect();
    let owned_mcps = snapshot.owned_mcp_keys();
    let registry_path = snapshot.native.as_ref().map(|(path, _)| path.as_path());
    let mut edit_out = apply_request(
        request,
        &mut target_manifest,
        &EditContext {
            catalog,
            registry_load: snapshot.registry(),
            registry_path,
            deployed_skills: &deployed_skills,
            owned_mcps: &owned_mcps,
            manifest_exists,
        },
    );
    hard_blockers.append(&mut edit_out.hard_blockers);

    let manifest_changed = *initial_manifest != target_manifest
        || (edit_out.ensure_manifest_saved && !manifest_exists);

    if manifest_changed && !manifest_exists {
        confirmable_blockers.push(ConfirmableBlocker::CreateManifest {
            path: Manifest::path_in(&canonical_root),
        });
    }

    let target_state = if target_manifest == *initial_manifest {
        initial_state.clone()
    } else {
        evaluate_project(
            project_root,
            catalog,
            snapshot
                .registry()
                .and_then(registry::RegistryLoad::registry),
            &target_manifest,
            ledger,
        )?
    };

    validate_project_paths(
        project_root,
        &canonical_root,
        ledger,
        &target_state,
        protected,
        &mut hard_blockers,
    );

    if !target_state.missing_presets.is_empty() {
        let missing_list: Vec<_> = target_state.missing_presets.iter().cloned().collect();
        warnings.push(format!(
            "Missing Preset(s) in registry: {}; passive removals are deferred",
            missing_list.join(", ")
        ));
    }

    let focus = Focus::for_request(request, snapshot, &target_state, &target_manifest);
    let skill_ops = plan_skill_ops(
        project_root,
        &canonical_root,
        ledger,
        &target_state,
        &target_manifest,
        focus.as_ref(),
        &edit_out,
        protected,
        &mut hard_blockers,
        &mut confirmable_blockers,
        &mut warnings,
    )?;

    let mcp = snapshot
        .native
        .as_ref()
        .map(|(path, native)| native.plan(path, &target_manifest, focus.as_ref().map(|f| &f.mcps)));
    if let Some(plan) = &mcp {
        hard_blockers.extend(plan.blockers.iter().cloned().map(HardBlocker::new));
        confirmable_blockers.extend(plan.confirmable_blockers());
        warnings.extend(plan.warnings.iter().cloned());
    }

    let has_managed_block = has_managed_gitignore_block(project_root, protected);
    let mcp_has_changes = mcp
        .as_ref()
        .is_some_and(crate::project::mcp::plan::Plan::has_changes);
    let has_managed_state = !target_state.effective_enabled.is_empty()
        || !ledger.deployed.is_empty()
        || has_managed_block
        || manifest_changed
        || !skill_ops.is_empty()
        || mcp_has_changes;

    let gitignore_plan = edit_out.gitignore_override.unwrap_or({
        if (target_manifest.gitignore || has_managed_block) && has_managed_state {
            GitignorePlan::Sync
        } else {
            GitignorePlan::None
        }
    });
    if gitignore_plan != GitignorePlan::None
        && let Err(error) = crate::project::git::check_gitignore_accessible(project_root, protected)
    {
        hard_blockers.push(HardBlocker::new(format!("{error:#}")));
    }

    dedup_preserve_order(&mut hard_blockers);
    dedup_preserve_order(&mut confirmable_blockers);

    Ok(PlannedMutation {
        request: request.clone(),
        registry_path: snapshot.native.as_ref().map(|(path, _)| path.clone()),
        initial_manifest: initial_manifest.clone(),
        initial_state: initial_state.clone(),
        target_manifest,
        manifest_changed,
        target_state,
        skill_ops,
        gitignore_plan,
        hard_blockers,
        confirmable_blockers,
        warnings,
        mcp,
    })
}

fn check_enabled_paths(
    project_root: &Path,
    canonical_root: &Path,
    protected: &[PathBuf],
    canonical_dest: &Path,
    skill: &EvaluatedSkill,
    hard_blockers: &mut Vec<HardBlocker>,
    confirmable_blockers: &mut Vec<ConfirmableBlocker>,
) -> Result<()> {
    if let Err(hb) = check_containment(canonical_dest, canonical_root, protected) {
        hard_blockers.push(hb);
    }
    for rel in &skill.desired_links {
        if let Err(hb) = check_containment(&project_root.join(rel), canonical_root, protected) {
            hard_blockers.push(hb);
        }
    }
    for rel in &skill.foreign_links {
        let abs = project_root.join(rel);
        let fp = fingerprint_foreign_entry(&abs)?;
        confirmable_blockers.push(ConfirmableBlocker::ForeignSymlinkTarget {
            skill: skill.name.clone(),
            path: abs,
            entry_fingerprint: fp,
        });
    }
    Ok(())
}

fn compute_central_hash(skill: &EvaluatedSkill, lib_path: &Path) -> Result<String> {
    if let Some(h) = &skill.central_hash {
        return Ok(h.clone());
    }
    hash_skill_dir(lib_path)
}

/// Computes a deterministic fingerprint for a foreign entry occupying a symlink target.
pub fn fingerprint_foreign_entry(path: &Path) -> Result<String> {
    let meta = fs::symlink_metadata(path)
        .with_context(|| format!("inspecting foreign entry '{}'", path.display()))?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(path)
            .with_context(|| format!("reading foreign symlink '{}'", path.display()))?;
        Ok(format!("symlink:{}", target.to_string_lossy()))
    } else if meta.is_dir() {
        let h = hash_skill_dir(path)?;
        Ok(format!("dir:{h}"))
    } else {
        let bytes =
            fs::read(path).with_context(|| format!("reading foreign file '{}'", path.display()))?;
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(&bytes);
        Ok(format!(
            "file:sha256:{}",
            crate::hash::to_lower_hex(&digest)
        ))
    }
}

fn dedup_preserve_order<T: Eq + std::hash::Hash + Clone>(items: &mut Vec<T>) {
    let mut seen = HashSet::new();
    items.retain(|x| seen.insert(x.clone()));
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use tempfile::TempDir;

    use crate::blocker::ConfirmableBlocker;
    use crate::fs_ops::{LockOutcome, ProjectLock};
    use crate::project::manifest::Manifest;

    fn acquire_lock(root: &std::path::Path) -> ProjectLock {
        match ProjectLock::try_acquire(root, &[]).unwrap() {
            LockOutcome::Acquired(lock) => lock,
            LockOutcome::Blocked(blocker) => panic!("unexpected lock blocker: {blocker}"),
        }
    }
    use crate::fs_ops::relative_symlink_target;
    use crate::hash::hash_skill_dir;
    use crate::project::ledger::{DeployedSkill, StateLedger};
    use crate::registry::Registry;
    use crate::skill::Skill;

    use crate::project::edit::Request;

    use super::{
        SkillOpKind, plan_mutation_with_protected, plan_mutation_with_registry_and_protected,
    };

    fn setup_catalog(lib: &Path) -> Registry {
        let make = |name: &str, body: &str| {
            let dir = lib.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("SKILL.md"), body).unwrap();
            Skill {
                name: name.into(),
                description: None,
                path: dir,
                tags: vec![],
                source_type: None,
                source_ref: None,
                deployed_to: vec![],
            }
        };
        Registry {
            installed_agents: ["codex".into()].into(),
            skills: Registry::index_skills([
                make("rust-best", "# Best\n"),
                make("rust-review", "# Review\n"),
                make("standalone", "# Standalone\n"),
            ]),
            ..Registry::default()
        }
    }

    fn write_rust_registry(root: &Path) -> std::path::PathBuf {
        let dir = root.join("agent-env");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            crate::registry::presets_path(&dir),
            "version = 1\n[presets.Rust]\nskills = [\"rust-best\", \"rust-review\"]\n",
        )
        .unwrap();
        dir
    }

    #[test]
    fn enable_and_disable_follow_idempotent_effective_set_and_branch_b_rules() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();
        let catalog = setup_catalog(&lib);
        let reg = write_rust_registry(tmp.path());

        // Enable preset Rust
        let mut m = Manifest::default();
        m.presets.enable("Rust");
        m.save(&proj, &[]).unwrap();

        // Enable skill already covered by preset -> manifest no-op!
        let plan = plan_mutation_with_registry_and_protected(
            &proj,
            &catalog,
            &Request::enable_skills(["rust-best"]),
            Some(&reg),
            &[],
        )
        .unwrap();
        assert!(!plan.manifest_changed);
        assert!(plan.target_manifest.skills.is_empty());
        assert!(!proj.join(".agents").exists()); // zero disk writes!

        // Disable skill covered by preset -> goes into skills as false
        let plan_dis = plan_mutation_with_registry_and_protected(
            &proj,
            &catalog,
            &Request::disable_skills(["rust-review"]),
            Some(&reg),
            &[],
        )
        .unwrap();
        assert!(plan_dis.manifest_changed);
        assert_eq!(
            plan_dis
                .target_manifest
                .skills
                .disabled_keys()
                .collect::<Vec<_>>(),
            vec!["rust-review"]
        );

        // Disable Branch B: manifest already removed skill, but ledger + dangling symlink remain
        let m2 = Manifest::default();
        m2.save(&proj, &[]).unwrap();
        let mut ledger = StateLedger::default();
        ledger.deployed.insert(
            "standalone".into(),
            DeployedSkill {
                content_hash: "sha256:abc".into(),
                deployed_at: "2026-12-02T01:00:00Z".into(),
                links: vec![".codex/skills/standalone".into()],
            },
        );
        ledger.save(&acquire_lock(&proj), &[]).unwrap();
        fs::create_dir_all(proj.join(".codex/skills")).unwrap();
        let link = proj.join(".codex/skills/standalone");
        symlink(
            relative_symlink_target(&link, &proj.join(".agents/skills/standalone")),
            &link,
        )
        .unwrap();

        let branch_b = plan_mutation_with_protected(
            &proj,
            &catalog,
            &Request::disable_skills(["standalone"]),
            &[],
        )
        .unwrap();
        assert!(matches!(
            branch_b.skill_ops[0].kind,
            SkillOpKind::GuardedRemove { on_disk: false, .. }
        ));
    }

    #[test]
    fn missing_preset_safeguards_and_preflight_batch_collection() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();
        let catalog = setup_catalog(&lib);
        let reg = write_rust_registry(tmp.path());

        // Manifest has MissingPreset + Rust + override on rust-review
        let mut m = Manifest::default();
        m.presets.enable("MissingPreset");
        m.presets.enable("Rust");
        m.skills.disable("rust-review");
        m.save(&proj, &[]).unwrap();

        // Ledger has stale skill from MissingPreset
        let mut ledger = StateLedger::default();
        ledger.deployed.insert(
            "from-missing".into(),
            DeployedSkill {
                content_hash: "sha256:11".into(),
                deployed_at: "2026-12-02T01:00:00Z".into(),
                links: vec![],
            },
        );
        ledger.save(&acquire_lock(&proj), &[]).unwrap();

        // Disabling Rust while MissingPreset remains preserves skills.disabled and defers stale cleanup!
        let plan = plan_mutation_with_registry_and_protected(
            &proj,
            &catalog,
            &Request::disable_presets(["Rust"]),
            Some(&reg),
            &[],
        )
        .unwrap();
        assert_eq!(
            plan.target_manifest
                .skills
                .disabled_keys()
                .collect::<Vec<_>>(),
            vec!["rust-review"]
        );
        assert!(
            !plan
                .skill_ops
                .iter()
                .any(|op| matches!(op.kind, SkillOpKind::GuardedRemove { .. }))
        );

        // All-or-nothing batch preflight: enable preset Rust where 2nd skill has unmanaged collision
        let m_clean = Manifest::default();
        m_clean.save(&proj, &[]).unwrap();
        let mut l_clean = StateLedger::default();
        l_clean.save(&acquire_lock(&proj), &[]).unwrap();
        let conflict_dir = proj.join(".agents/skills/rust-review");
        fs::create_dir_all(&conflict_dir).unwrap();
        fs::write(conflict_dir.join("SKILL.md"), "# Conflict!\n").unwrap();

        let preset_plan = plan_mutation_with_registry_and_protected(
            &proj,
            &catalog,
            &Request::enable_presets(["Rust"]),
            Some(&reg),
            &[],
        )
        .unwrap();
        assert!(preset_plan.confirmable_blockers.iter().any(|b| matches!(
            b,
            ConfirmableBlocker::UnmanagedCanonicalCollision { skill, .. } if skill == "rust-review"
        )));

        // Missing skill triggers Class A HardBlocker even in batch
        let missing_plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &Request::enable_skills(["standalone", "ghost"]),
            &[],
        )
        .unwrap();
        assert!(
            missing_plan
                .hard_blockers
                .iter()
                .any(|b| b.to_string().contains("missing skill") && b.to_string().contains("ghost"))
        );

        // UpdateSkills targets only requested outdated skill
        let mut m_out = Manifest::new(catalog.installed_agents.clone());
        m_out.skills.enable("rust-best");
        m_out.skills.enable("standalone");
        m_out.save(&proj, &[]).unwrap();
        for (name, body) in [("rust-best", "# Old\n"), ("standalone", "# Old\n")] {
            let d = proj.join(".agents/skills").join(name);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("SKILL.md"), body).unwrap();
            let h = hash_skill_dir(&d).unwrap();
            let link = proj.join(".codex/skills").join(name);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(relative_symlink_target(&link, &d), &link).unwrap();
            l_clean.deployed.insert(
                name.into(),
                DeployedSkill {
                    content_hash: h,
                    deployed_at: "2026-12-02T01:00:00Z".into(),
                    links: vec![format!(".codex/skills/{name}")],
                },
            );
        }
        l_clean.save(&acquire_lock(&proj), &[]).unwrap();

        let upd = plan_mutation_with_protected(
            &proj,
            &catalog,
            &Request::update_skills(["standalone"]),
            &[],
        )
        .unwrap();
        assert_eq!(upd.skill_ops.len(), 1);
        assert_eq!(upd.skill_ops[0].skill, "standalone");
        assert!(matches!(
            upd.skill_ops[0].kind,
            SkillOpKind::CopyAndRecord { .. }
        ));

        // Unknown/ineligible agent produces a Class A HardBlocker
        let ineligible = plan_mutation_with_protected(
            &proj,
            &catalog,
            &Request::disable_agents(["unknown-agent"]),
            &[],
        )
        .unwrap();
        assert!(
            ineligible
                .hard_blockers
                .iter()
                .any(|b| b.to_string().contains("not eligible"))
        );
    }
}
