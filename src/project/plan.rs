//! Phase 1 lock-free mutation planner, toggle set-algebra, and preflight blocker collection.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};

use crate::blocker::{ConfirmableBlocker, HardBlocker};
use crate::fs_ops::{
    canonicalize_project_root, check_containment, is_managed_symlink, validate_relative_path,
    validate_skill_name,
};
use crate::hash::hash_skill_dir;
use crate::project::git::has_managed_gitignore_block;
use crate::project::items::ItemKind;
use crate::project::ledger::StateLedger;
use crate::project::manifest::{self, Manifest};
use crate::project::mcp::commands;
use crate::project::state::{
    EvaluatedSkill, ProjectState, RepairReason, SkillStatus, evaluate_project,
};
use crate::registry;
use crate::registry::Registry;

/// The selection operation shared by skill and MCP catalogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionAction {
    /// Enable matching skills and servers.
    Enable,
    /// Disable matching skills and servers.
    Disable,
    /// Enable matching presets.
    EnablePreset,
    /// Disable matching presets.
    DisablePreset,
}

impl SelectionAction {
    pub fn skill_intent(self, names: Vec<String>) -> MutationIntent {
        match self {
            Self::Enable => MutationIntent::EnableSkills(names),
            Self::Disable => MutationIntent::DisableSkills(names),
            Self::EnablePreset => MutationIntent::EnablePresets(names),
            Self::DisablePreset => MutationIntent::DisablePresets(names),
        }
    }

    pub fn mcp_change(self, id: String) -> commands::SelectionChange {
        match self {
            Self::Enable => commands::SelectionChange::EnableServer(id),
            Self::Disable => commands::SelectionChange::DisableServer(id),
            Self::EnablePreset => commands::SelectionChange::EnablePreset(id),
            Self::DisablePreset => commands::SelectionChange::DisablePreset(id),
        }
    }
}

/// High-level user or TUI mutation intent executed through the 3-phase transaction engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MutationIntent {
    Init,
    EnableSkills(Vec<String>),
    DisableSkills(Vec<String>),
    EnablePresets(Vec<String>),
    DisablePresets(Vec<String>),
    Sync {
        update: bool,
    },
    UpdateSkills(Vec<String>),
    /// Reconciles one Library item (or a preset's members), optionally changing its selection.
    ReconcileItem {
        kind: ItemKind,
        id: String,
        enabled: Option<bool>,
        registry_path: Option<PathBuf>,
    },
    DisableAgents(Vec<String>),
    EnableAgents(Vec<String>),
    ResetAgents,
    UpdateGitignore {
        remove: bool,
    },
    SetGitignore {
        enabled: bool,
    },
    /// Matches names across both catalogs, deploying skills and staging MCP selections.
    Select {
        names: Vec<String>,
        action: SelectionAction,
        registry_path: PathBuf,
    },
    /// Applies actions in order, then reconciles their final state in one transaction.
    Batch(Vec<MutationIntent>),
    /// Plans skills and MCP together before either domain can apply.
    Combined {
        skills: Box<MutationIntent>,
        registry_path: PathBuf,
    },
    /// Disables exactly the confirmed missing selections and reconciles MCP only.
    DisableMissingMcp {
        kind: ItemKind,
        ids: BTreeSet<String>,
        registry_path: PathBuf,
    },
    /// Changes the manifest selection. Combined plans also reconcile native files.
    McpSelection {
        change: crate::project::mcp::commands::SelectionChange,
        registry_path: PathBuf,
    },
}

impl MutationIntent {
    /// Creates an item operation whose registry is loaded for presets and MCP servers.
    pub fn project_item(
        kind: ItemKind,
        id: String,
        enabled: Option<bool>,
        registry: Option<&Path>,
    ) -> Self {
        Self::ReconcileItem {
            kind,
            id,
            enabled,
            registry_path: match kind {
                ItemKind::Preset | ItemKind::McpServer => registry.map(Path::to_owned),
                ItemKind::Skill => None,
            },
        }
    }
}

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

/// Complete Phase 1 plan, concurrency snapshots, and collected blockers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedMutation {
    pub intent: MutationIntent,
    pub registry_path: Option<PathBuf>,
    pub toml_snapshot: Option<[u8; 32]>,
    pub ledger_snapshot: Option<[u8; 32]>,
    pub initial_manifest: Manifest,
    pub initial_state: ProjectState,
    pub target_manifest: Manifest,
    pub manifest_changed: bool,
    pub target_state: ProjectState,
    pub skill_ops: Vec<PlannedSkillOp>,
    pub pending_cleanup_count: usize,
    pub gitignore_plan: GitignorePlan,
    pub hard_blockers: Vec<HardBlocker>,
    pub confirmable_blockers: Vec<ConfirmableBlocker>,
    pub warnings: Vec<String>,
    pub mcp: Option<crate::project::mcp::plan::Plan>,
}

impl PlannedMutation {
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

fn intent_registry_path(intent: &MutationIntent) -> Option<&Path> {
    match intent {
        MutationIntent::ReconcileItem { registry_path, .. } => registry_path.as_deref(),
        MutationIntent::DisableMissingMcp { registry_path, .. }
        | MutationIntent::Select { registry_path, .. }
        | MutationIntent::Combined { registry_path, .. }
        | MutationIntent::McpSelection { registry_path, .. } => Some(registry_path.as_path()),
        MutationIntent::Batch(children) => children.iter().find_map(intent_registry_path),
        _ => None,
    }
}

/// Plans a mutation purely in memory with zero disk writes (Phase 1).
pub fn plan_mutation(
    project_root: &Path,
    catalog: &Registry,
    intent: &MutationIntent,
) -> Result<PlannedMutation> {
    let protected = catalog.default_protected_paths();
    let registry = intent_registry_path(intent)
        .map(Path::to_path_buf)
        .or_else(|| registry::default_dir().ok());
    plan_mutation_with_registry_and_protected(
        project_root,
        catalog,
        intent,
        registry.as_deref(),
        &protected,
    )
}

/// Pure testable variant of [`plan_mutation`] with explicit protected paths.
pub fn plan_mutation_with_protected(
    project_root: &Path,
    catalog: &Registry,
    intent: &MutationIntent,
    protected: &[PathBuf],
) -> Result<PlannedMutation> {
    plan_mutation_with_registry_and_protected(
        project_root,
        catalog,
        intent,
        intent_registry_path(intent),
        protected,
    )
}

pub(crate) fn plan_mutation_with_registry_and_protected(
    project_root: &Path,
    catalog: &Registry,
    intent: &MutationIntent,
    registry: Option<&Path>,
    protected: &[PathBuf],
) -> Result<PlannedMutation> {
    let snapshot = ProjectSnapshot::load(project_root, catalog, registry, protected)?;
    plan_intent(&snapshot, catalog, intent, protected, false)
}

/// Observations shared by both interactive frontends until an explicit reload.
pub struct ProjectSnapshot {
    pub(super) manifest: Manifest,
    pub(super) state: ProjectState,
    ledger: StateLedger,
    toml_snapshot: Option<[u8; 32]>,
    ledger_snapshot: Option<[u8; 32]>,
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
        let toml_snapshot = manifest::snapshot_hash(&Manifest::path_in(root))?;
        let manifest = Manifest::load(root)?;
        let (ledger, ledger_snapshot) = StateLedger::read_snapshot(root, protected)?;
        let native = registry
            .map(|(path, definitions)| {
                crate::project::mcp::plan::Snapshot::load(root, definitions, catalog, protected)
                    .map(|snapshot| (path.to_owned(), snapshot))
            })
            .transpose()?;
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
            toml_snapshot,
            ledger_snapshot,
            native,
        })
    }

    pub fn registry(&self) -> Option<&registry::RegistryLoad> {
        self.native.as_ref().map(|(_, n)| &n.registry)
    }

    /// Evaluate deployment status without requesting any selection changes.
    pub fn status(&self, catalog: &Registry, protected: &[PathBuf]) -> Result<PlannedMutation> {
        self.plan(catalog, MutationIntent::Batch(Vec::new()), protected)
    }

    /// Plan one interactive action against the open snapshot.
    pub fn plan(
        &self,
        catalog: &Registry,
        intent: MutationIntent,
        protected: &[PathBuf],
    ) -> Result<PlannedMutation> {
        let intent = match (&self.native, intent) {
            (
                _,
                scoped @ (MutationIntent::ReconcileItem { .. }
                | MutationIntent::SetGitignore { .. }
                | MutationIntent::DisableMissingMcp { .. }),
            ) => scoped,
            (Some((registry_path, _)), skills) => MutationIntent::Combined {
                skills: Box::new(skills),
                registry_path: registry_path.clone(),
            },
            (None, intent) => intent,
        };
        plan_intent(self, catalog, &intent, protected, true)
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
    mcp_only: bool,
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
    if mcp_only {
        return;
    }
    for rec in &ledger.pending_cleanup {
        if let Err(hb) = rec.resolve_path(project_root, protected) {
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

fn resolve_reconcile_scope(
    intent: &MutationIntent,
    snapshot: &ProjectSnapshot,
    target_manifest: &Manifest,
    options: &mut MutationOptions,
) -> (Option<BTreeSet<String>>, Option<BTreeSet<String>>) {
    match intent {
        MutationIntent::ReconcileItem {
            kind, id, enabled, ..
        } => match kind {
            ItemKind::Skill => {
                let ids = BTreeSet::from([id.clone()]);
                if enabled.is_none() {
                    options.update_skills.extend(ids.iter().cloned());
                }
                (Some(ids), None)
            }
            ItemKind::McpServer => (Some(BTreeSet::new()), Some(BTreeSet::from([id.clone()]))),
            ItemKind::Preset => {
                let preset = snapshot
                    .registry()
                    .and_then(registry::RegistryLoad::registry)
                    .and_then(|reg| reg.find_preset(id))
                    .map(|(_, preset)| preset);
                let skills = preset.map(|p| p.skills.clone()).unwrap_or_default();
                if enabled.is_none() {
                    options.update_skills.extend(skills.iter().cloned());
                }
                let mcps = if let Some(preset) = preset {
                    (!preset.mcps.is_empty()).then(|| preset.mcps.clone())
                } else if *enabled == Some(false) {
                    snapshot
                        .native
                        .as_ref()
                        .map(|(_, native)| native.cleanup_scope(target_manifest))
                        .filter(|ids| !ids.is_empty())
                } else {
                    None
                };
                (Some(skills), mcps)
            }
        },
        MutationIntent::SetGitignore { .. } | MutationIntent::DisableMissingMcp { .. } => {
            (Some(BTreeSet::new()), None)
        }
        _ => (None, None),
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_skill_ops(
    project_root: &Path,
    canonical_root: &Path,
    ledger: &StateLedger,
    target_state: &ProjectState,
    skill_scope: Option<&BTreeSet<String>>,
    options: &MutationOptions,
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
        if skill_scope.is_some_and(|ids| !ids.contains(name)) {
            continue;
        }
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
                let explicit_disable = options.explicit_disable_targets.contains(name);
                if target_state.any_missing_preset && !explicit_disable {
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
    }

    // Disable Branch B dangling managed symlink cleanup for explicitly disabled skills not in ledger.
    for name in &options.explicit_disable_targets {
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

fn plan_mcp_phase(
    intent: &MutationIntent,
    snapshot: &ProjectSnapshot,
    target_manifest: &Manifest,
    catalog: &Registry,
    protected: &[PathBuf],
    mcp_scope: Option<&BTreeSet<String>>,
) -> Result<Option<crate::project::mcp::plan::Plan>> {
    let project_root = &snapshot.state.project_root;
    match intent {
        MutationIntent::Combined { registry_path, .. } => {
            Ok(Some(if let Some((path, native)) = &snapshot.native {
                native.plan(path, target_manifest, catalog)
            } else {
                crate::project::mcp::plan::plan(
                    project_root,
                    registry_path,
                    target_manifest,
                    catalog,
                    protected,
                )
            }))
        }
        MutationIntent::DisableMissingMcp { kind, ids, .. } => {
            let (path, native) = snapshot
                .native
                .as_ref()
                .ok_or_else(|| anyhow!("MCP apply stopped: MCP registry is unavailable"))?;
            let scope = if *kind == ItemKind::Preset {
                native.cleanup_scope(target_manifest)
            } else {
                ids.clone()
            };
            Ok(Some(native.plan_scoped(
                path,
                target_manifest,
                catalog,
                Some(&scope),
            )))
        }
        MutationIntent::ReconcileItem {
            kind: ItemKind::McpServer,
            ..
        } => {
            let (path, native) = snapshot
                .native
                .as_ref()
                .ok_or_else(|| anyhow!("MCP apply stopped: MCP registry is unavailable"))?;
            Ok(Some(native.plan_scoped(
                path,
                target_manifest,
                catalog,
                mcp_scope,
            )))
        }
        MutationIntent::ReconcileItem {
            kind: ItemKind::Preset,
            ..
        } => {
            let Some(scope) = mcp_scope else {
                return Ok(None);
            };
            let (path, native) = snapshot
                .native
                .as_ref()
                .ok_or_else(|| anyhow!("MCP apply stopped: MCP registry is unavailable"))?;
            Ok(Some(native.plan_scoped(
                path,
                target_manifest,
                catalog,
                Some(scope),
            )))
        }
        _ => Ok(None),
    }
}

pub(super) fn plan_command(
    snapshot: &ProjectSnapshot,
    registry: &Registry,
    intent: &MutationIntent,
    protected: &[PathBuf],
) -> Result<PlannedMutation> {
    plan_intent(snapshot, registry, intent, protected, false)
}

fn plan_intent(
    snapshot: &ProjectSnapshot,
    catalog: &Registry,
    intent: &MutationIntent,
    protected: &[PathBuf],
    interactive: bool,
) -> Result<PlannedMutation> {
    let project_root = &snapshot.state.project_root;
    let canonical_root = canonicalize_project_root(project_root)?;
    let ledger = &snapshot.ledger;
    let initial_manifest = &snapshot.manifest;
    let initial_state = &snapshot.state;
    let toml_snapshot = snapshot.toml_snapshot;
    let mut hard_blockers = Vec::new();
    let mut confirmable_blockers = Vec::new();
    let mut warnings = Vec::new();

    let mcp_only = matches!(intent, MutationIntent::DisableMissingMcp { .. });
    let mut target_manifest = initial_manifest.clone();
    let manifest_exists = toml_snapshot.is_some();
    let mut options = MutationOptions::default();
    apply_intent(
        intent,
        &mut target_manifest,
        &IntentContext {
            catalog,
            ledger,
            initial_state,
            interactive,
            registry: snapshot.registry(),
            manifest_exists,
        },
        &mut options,
    )?;
    hard_blockers.append(&mut options.hard_blockers);

    let manifest_changed =
        *initial_manifest != target_manifest || (options.init && !manifest_exists);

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
        mcp_only,
        &mut hard_blockers,
    );

    if !target_state.missing_presets.is_empty() {
        let missing_list: Vec<_> = target_state.missing_presets.iter().cloned().collect();
        warnings.push(format!(
            "Missing Preset(s) in registry: {}; passive stale cleanup and override pruning are deferred",
            missing_list.join(", ")
        ));
    }

    let (skill_scope, mcp_scope) =
        resolve_reconcile_scope(intent, snapshot, &target_manifest, &mut options);
    let skill_ops = plan_skill_ops(
        project_root,
        &canonical_root,
        ledger,
        &target_state,
        skill_scope.as_ref(),
        &options,
        protected,
        &mut hard_blockers,
        &mut confirmable_blockers,
        &mut warnings,
    )?;

    let mcp = plan_mcp_phase(
        intent,
        snapshot,
        &target_manifest,
        catalog,
        protected,
        mcp_scope.as_ref(),
    )?;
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

    let gitignore_plan = options.gitignore.unwrap_or({
        if !mcp_only && (target_manifest.gitignore || has_managed_block) && has_managed_state {
            GitignorePlan::Sync
        } else {
            GitignorePlan::None
        }
    });
    if gitignore_plan == GitignorePlan::Sync
        && mcp_has_changes
        && let Err(error) = crate::project::git::mcp_ignore_entries(project_root, protected)
    {
        hard_blockers.push(HardBlocker::new(format!("{error:#}")));
    }

    dedup_preserve_order(&mut hard_blockers);
    dedup_preserve_order(&mut confirmable_blockers);

    Ok(PlannedMutation {
        intent: intent.clone(),
        registry_path: snapshot.native.as_ref().map(|(path, _)| path.clone()),
        toml_snapshot,
        ledger_snapshot: snapshot.ledger_snapshot,
        initial_manifest: initial_manifest.clone(),
        initial_state: initial_state.clone(),
        target_manifest,
        manifest_changed,
        target_state,
        skill_ops,
        pending_cleanup_count: if mcp_only {
            0
        } else {
            ledger.pending_cleanup.len()
        },
        gitignore_plan,
        hard_blockers,
        confirmable_blockers,
        warnings,
        mcp,
    })
}

#[derive(Default)]
struct MutationOptions {
    init: bool,
    explicit_disable_targets: BTreeSet<String>,
    update_all: bool,
    update_skills: HashSet<String>,
    gitignore: Option<GitignorePlan>,
    hard_blockers: Vec<HardBlocker>,
}

struct IntentContext<'a> {
    interactive: bool,
    registry: Option<&'a registry::RegistryLoad>,
    catalog: &'a Registry,
    ledger: &'a StateLedger,
    initial_state: &'a ProjectState,
    manifest_exists: bool,
}

fn apply_intent(
    intent: &MutationIntent,
    target_manifest: &mut Manifest,
    context: &IntentContext<'_>,
    options: &mut MutationOptions,
) -> Result<()> {
    let loaded_registry = context.registry.and_then(registry::RegistryLoad::registry);
    let covered_by_preset = |manifest: &Manifest, name: &str| {
        manifest.presets.enabled_keys().any(|preset| {
            loaded_registry
                .and_then(|reg| reg.find_preset(preset))
                .is_some_and(|(_, p)| p.skills.contains(name))
        })
    };
    let enabled = |manifest: &Manifest, name: &str, covered: bool| {
        (covered || manifest.skills.is_enabled(name)) && !manifest.skills.is_disabled(name)
    };
    let is_missing_preset =
        |preset: &str| loaded_registry.is_none_or(|reg| reg.find_preset(preset).is_none());

    match intent {
        MutationIntent::Init => options.init = true,
        MutationIntent::EnableSkills(names) => {
            for name in names {
                if let Err(hb) = validate_skill_name(name) {
                    options.hard_blockers.push(hb);
                    continue;
                }
                if context.catalog.find_skill(name).is_none() {
                    options.hard_blockers.push(HardBlocker::new(format!(
                        "missing skill in Skills Manager library: '{name}'"
                    )));
                    continue;
                }
                options.explicit_disable_targets.remove(name);
                let covered = covered_by_preset(target_manifest, name);
                if !enabled(target_manifest, name, covered) {
                    if covered {
                        target_manifest.skills.remove(name);
                    } else {
                        target_manifest.skills.enable(name.clone());
                    }
                }
            }
        }
        MutationIntent::DisableSkills(names) => {
            for name in names {
                if let Err(hb) = validate_skill_name(name) {
                    options.hard_blockers.push(hb);
                    continue;
                }
                options.explicit_disable_targets.insert(name.clone());

                let covered = covered_by_preset(target_manifest, name);
                let in_eff = enabled(target_manifest, name, covered);
                let in_ledger = context.ledger.deployed.contains_key(name);
                let any_missing = target_manifest
                    .presets
                    .enabled_keys()
                    .any(&is_missing_preset);

                if in_eff || (in_ledger && any_missing) {
                    if covered || any_missing {
                        target_manifest.skills.disable(name.clone());
                    } else {
                        target_manifest.skills.remove(name);
                    }
                } else if !any_missing && !covered && target_manifest.skills.is_disabled(name) {
                    // Branch B: prune override only when safe (!any_missing && !covered).
                    target_manifest.skills.remove(name);
                }
            }
        }
        MutationIntent::EnablePresets(names) => {
            if let Some(registry::RegistryLoad::Failed(reason)) = context.registry {
                options.hard_blockers.push(HardBlocker::new(reason.clone()));
            } else {
                for preset_name in names {
                    let Some((reg_id, preset)) =
                        loaded_registry.and_then(|reg| reg.find_preset(preset_name))
                    else {
                        options.hard_blockers.push(HardBlocker::new(format!(
                            "missing preset in registry: '{preset_name}'"
                        )));
                        continue;
                    };
                    let canonical = preset.name.trim();
                    if preset_name != canonical {
                        target_manifest.presets.remove(preset_name);
                    }
                    if reg_id != canonical {
                        target_manifest.presets.remove(reg_id);
                    }
                    target_manifest.presets.enable(canonical.to_owned());
                }
            }
        }
        MutationIntent::DisablePresets(names) => {
            let mut remove_set: HashSet<String> = names.iter().cloned().collect();
            if let Some(reg) = loaded_registry {
                for name in names {
                    if let Some((reg_id, preset)) = reg.find_preset(name) {
                        remove_set.insert(reg_id.to_owned());
                        remove_set.insert(preset.name.trim().to_owned());
                    }
                }
            }
            target_manifest
                .presets
                .retain(|p, _| !remove_set.contains(p));

            // Recompute missing-preset safeguard on remaining enabled presets before pruning overrides.
            let remaining_missing = target_manifest
                .presets
                .enabled_keys()
                .any(&is_missing_preset);

            if !remaining_missing {
                let mut remaining_covered = BTreeSet::new();
                for preset_name in target_manifest.presets.enabled_keys() {
                    if let Some((_, preset)) =
                        loaded_registry.and_then(|reg| reg.find_preset(preset_name))
                    {
                        remaining_covered.extend(preset.skills.iter().cloned());
                    }
                }
                target_manifest
                    .skills
                    .retain(|s, enabled| enabled || remaining_covered.contains(s));
            }
        }
        MutationIntent::ReconcileItem {
            kind,
            id,
            enabled,
            registry_path,
        } => {
            if let Some(enabled) = enabled {
                let edit = match (kind, *enabled) {
                    (ItemKind::Skill, true) => MutationIntent::EnableSkills(vec![id.clone()]),
                    (ItemKind::Skill, false) => MutationIntent::DisableSkills(vec![id.clone()]),
                    (ItemKind::Preset, true) => MutationIntent::EnablePresets(vec![id.clone()]),
                    (ItemKind::Preset, false) => MutationIntent::DisablePresets(vec![id.clone()]),
                    (ItemKind::McpServer, true) => MutationIntent::McpSelection {
                        change: commands::SelectionChange::EnableServer(id.clone()),
                        registry_path: registry_path.clone().ok_or_else(|| {
                            anyhow!("MCP apply stopped: MCP registry is unavailable")
                        })?,
                    },
                    (ItemKind::McpServer, false) => MutationIntent::McpSelection {
                        change: commands::SelectionChange::DisableServer(id.clone()),
                        registry_path: registry_path.clone().ok_or_else(|| {
                            anyhow!("MCP apply stopped: MCP registry is unavailable")
                        })?,
                    },
                };
                apply_intent(&edit, target_manifest, context, options)?;
            }
        }
        MutationIntent::Sync { update } => options.update_all |= update,
        MutationIntent::UpdateSkills(names) => {
            for name in names {
                if let Err(hb) = validate_skill_name(name) {
                    options.hard_blockers.push(hb);
                } else {
                    options.update_skills.insert(name.clone());
                }
            }
        }
        MutationIntent::DisableAgents(keys) => {
            apply_agent_toggle(keys, context, options, |key| {
                target_manifest.agents.disable(key.to_owned());
            })?;
        }
        MutationIntent::EnableAgents(keys) => {
            apply_agent_toggle(keys, context, options, |key| {
                target_manifest.agents.remove(key);
            })?;
        }
        MutationIntent::ResetAgents => {
            target_manifest.agents.clear();
        }
        MutationIntent::UpdateGitignore { remove } => {
            options.gitignore = Some(if *remove {
                GitignorePlan::Remove
            } else {
                GitignorePlan::Sync
            });
            if context.manifest_exists {
                target_manifest.gitignore = !*remove;
            }
        }
        MutationIntent::SetGitignore { enabled } => {
            target_manifest.gitignore = *enabled;
            options.gitignore = Some(if *enabled {
                GitignorePlan::Sync
            } else {
                GitignorePlan::Remove
            });
        }
        MutationIntent::Select {
            names,
            action,
            registry_path,
        } => apply_catalog_selection(
            target_manifest,
            context,
            options,
            names,
            *action,
            registry_path,
        )?,
        MutationIntent::Batch(intents) => {
            for intent in intents {
                apply_intent(intent, target_manifest, context, options)?;
            }
        }
        MutationIntent::Combined { skills, .. } => {
            apply_intent(skills, target_manifest, context, options)?
        }
        MutationIntent::DisableMissingMcp {
            kind,
            ids,
            registry_path,
        } => {
            let current = context
                .registry
                .and_then(registry::RegistryLoad::registry)
                .map(|registry| target_manifest.missing_enabled(registry, *kind));
            if ids.is_empty() || current.as_ref() != Some(ids) {
                options
                    .hard_blockers
                    .push(HardBlocker::stale_snapshot(registry_path.display()));
            } else {
                for id in ids {
                    if *kind == ItemKind::Preset {
                        target_manifest.presets.remove(id);
                    } else {
                        target_manifest.mcps.disable(id.clone());
                    }
                }
            }
        }
        MutationIntent::McpSelection {
            change,
            registry_path,
        } => {
            if let Some(load) = context.registry {
                if let Err(error) = commands::change_selections_from_registry(
                    target_manifest,
                    std::slice::from_ref(change),
                    load.registry(),
                    registry_path,
                ) {
                    let reason = match load {
                        registry::RegistryLoad::Failed(reason) => reason.clone(),
                        _ => format!("{error:#}"),
                    };
                    options.hard_blockers.push(HardBlocker::new(reason));
                }
            } else {
                commands::change_selection(target_manifest, change, registry_path)?;
            }
        }
    }
    Ok(())
}

fn apply_agent_toggle(
    keys: &[String],
    context: &IntentContext<'_>,
    options: &mut MutationOptions,
    mut mutate: impl FnMut(&str),
) -> Result<()> {
    for key in keys {
        if let Err(error) = ensure_agent_eligible(context.catalog, key) {
            if !context.interactive {
                return Err(error);
            }
            options
                .hard_blockers
                .push(HardBlocker::new(format!("{error:#}")));
            continue;
        }
        mutate(key);
    }
    Ok(())
}

fn apply_catalog_selection(
    manifest: &mut Manifest,
    context: &IntentContext<'_>,
    options: &mut MutationOptions,
    names: &[String],
    action: SelectionAction,
    registry_path: &Path,
) -> Result<()> {
    let registry = registry::load(registry_path)?;
    let enabling = matches!(
        action,
        SelectionAction::Enable | SelectionAction::EnablePreset
    );
    let presets = matches!(
        action,
        SelectionAction::EnablePreset | SelectionAction::DisablePreset
    );
    if presets {
        if enabling {
            let mut matched = Vec::new();
            for name in names {
                if registry
                    .as_ref()
                    .and_then(|reg| reg.find_preset(name))
                    .is_some()
                {
                    matched.push(name.clone());
                } else {
                    options
                        .hard_blockers
                        .push(HardBlocker::new(format!("unknown preset: '{name}'")));
                }
            }
            if !matched.is_empty() {
                apply_intent(
                    &MutationIntent::EnablePresets(matched),
                    manifest,
                    context,
                    options,
                )?;
            }
        } else {
            apply_intent(
                &MutationIntent::DisablePresets(names.to_vec()),
                manifest,
                context,
                options,
            )?;
        }
        return Ok(());
    }

    let mut skills = Vec::new();
    let mut mcp = Vec::new();
    for name in names {
        let in_skills = context.catalog.find_skill(name).is_some()
            || (!enabling && context.initial_state.skills.contains_key(name));
        let in_registry = registry.as_ref().is_some_and(|registry| {
            registry.resolve_server_id(name).is_some()
                || (!enabling
                    && manifest.presets.enabled_keys().any(|key| {
                        registry
                            .find_preset(key)
                            .is_some_and(|(_, preset)| preset.mcps.contains(name))
                    }))
        });
        let configured_mcp = manifest.mcps.contains(name)
            || registry.as_ref().is_some_and(|registry| {
                registry
                    .resolve_server_id(name)
                    .is_some_and(|id| manifest.mcps.contains(registry.server_key(id)))
            });
        let in_mcp = in_registry || (!enabling && configured_mcp);

        if in_skills || (!enabling && !in_mcp) {
            skills.push(name.clone());
        }
        if in_mcp {
            mcp.push(action.mcp_change(name.clone()));
        }
        if enabling && !in_skills && !in_mcp {
            options.hard_blockers.push(HardBlocker::new(format!(
                "unknown skill or MCP server: '{name}'"
            )));
        }
    }
    if !skills.is_empty() {
        apply_intent(&action.skill_intent(skills), manifest, context, options)?;
    }
    commands::change_selections_from_registry(manifest, &mcp, registry.as_ref(), registry_path)
}

fn ensure_agent_eligible(catalog: &Registry, key: &str) -> Result<()> {
    crate::agent::check_toggle_eligible(key, &catalog.installed_agents)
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

    use super::{
        MutationIntent, SkillOpKind, plan_mutation_with_protected,
        plan_mutation_with_registry_and_protected,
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
            &MutationIntent::EnableSkills(vec!["rust-best".into()]),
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
            &MutationIntent::DisableSkills(vec!["rust-review".into()]),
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
            &MutationIntent::DisableSkills(vec!["standalone".into()]),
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
            &MutationIntent::DisablePresets(vec!["Rust".into()]),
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
            &MutationIntent::EnablePresets(vec!["Rust".into()]),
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
            &MutationIntent::EnableSkills(vec!["standalone".into(), "ghost".into()]),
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
        let mut m_out = Manifest::default();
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
            &MutationIntent::UpdateSkills(vec!["standalone".into()]),
            &[],
        )
        .unwrap();
        assert_eq!(upd.skill_ops.len(), 1);
        assert_eq!(upd.skill_ops[0].skill, "standalone");
        assert!(matches!(
            upd.skill_ops[0].kind,
            SkillOpKind::CopyAndRecord { .. }
        ));

        // Canonical agent cannot be disabled
        let err = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::DisableAgents(vec!["unknown-agent".into()]),
            &[],
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("not eligible"));
    }
}
