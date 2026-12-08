//! Phase 1 lock-free mutation planner, toggle set-algebra, and preflight blocker collection.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::{self, Manifest};
use crate::engine::state::{
    EvaluatedSkill, ProjectState, RepairReason, SkillStatus,
    evaluate_project_with_known_mcp_presets,
};
use crate::error::{AppError, ConfirmableBlocker, HardBlocker};
use crate::fs_ops::{
    canonicalize_project_root, check_containment, is_managed_symlink, validate_relative_path,
    validate_skill_name,
};
use crate::git::has_managed_gitignore_block;
use crate::hash::hash_skill_dir;
use crate::ledger::StateLedger;
use crate::library::Kind;
use crate::mcp::{commands, registry};
use crate::skills_manager::Catalog;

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
    pub(crate) fn skill_intent(self, names: Vec<String>) -> MutationIntent {
        match self {
            Self::Enable => MutationIntent::EnableSkills(names),
            Self::Disable => MutationIntent::DisableSkills(names),
            Self::EnablePreset => MutationIntent::EnablePresets(names),
            Self::DisablePreset => MutationIntent::DisablePresets(names),
        }
    }

    pub(crate) fn mcp_change(self, id: String) -> commands::SelectionChange {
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
        kind: Kind,
        id: String,
        enabled: Option<bool>,
        registry_path: Option<PathBuf>,
    },
    /// Reconcile the members of two same-name presets in one project operation.
    ReconcilePresetPair {
        skill_name: String,
        mcp_id: String,
        enabled: Option<bool>,
        registry_path: PathBuf,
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
    /// Applies staged actions in order, then reconciles their final state in one transaction.
    Batch(Vec<MutationIntent>),
    /// Plans skills and MCP together before either domain can apply.
    Combined {
        skills: Box<MutationIntent>,
        registry_path: PathBuf,
    },
    /// Disables exactly the confirmed missing selections and reconciles MCP only.
    DisableMissingMcp {
        kind: Kind,
        ids: BTreeSet<String>,
        registry_path: PathBuf,
    },
    /// Alters only the draft's MCP selection until a combined save or staged CLI write.
    McpSelection {
        change: crate::mcp::commands::SelectionChange,
        registry_path: PathBuf,
    },
}

impl MutationIntent {
    /// Creates an item operation whose native registry is required only for MCP.
    pub fn library_item(
        kind: Kind,
        id: String,
        enabled: Option<bool>,
        registry: Option<&Path>,
    ) -> Self {
        Self::ReconcileItem {
            kind,
            id,
            enabled,
            registry_path: match kind {
                Kind::McpServer | Kind::McpPreset => registry.map(Path::to_owned),
                _ => None,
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
    pub toml_snapshot: Option<[u8; 32]>,
    pub ledger_snapshot: Option<[u8; 32]>,
    pub initial_manifest: Manifest,
    pub initial_state: ProjectState,
    pub target_manifest: Manifest,
    pub manifest_changed: bool,
    pub unresolved_intent: bool,
    pub target_state: ProjectState,
    pub skill_ops: Vec<PlannedSkillOp>,
    pub pending_cleanup_count: usize,
    pub gitignore_plan: GitignorePlan,
    pub hard_blockers: Vec<HardBlocker>,
    pub confirmable_blockers: Vec<ConfirmableBlocker>,
    pub warnings: Vec<String>,
    pub mcp: Option<crate::mcp::plan::Plan>,
}

impl PlannedMutation {
    pub fn retains_edits(&self, edits: &[MutationIntent]) -> bool {
        self.manifest_changed
            || self.unresolved_intent
            || edits.iter().any(|intent| {
                matches!(
                    intent,
                    MutationIntent::Sync { .. }
                        | MutationIntent::UpdateSkills(_)
                        | MutationIntent::ReconcileItem { .. }
                        | MutationIntent::ReconcilePresetPair { .. }
                )
            })
    }

    /// Returns `true` if any operation in the plan mutates disk state.
    pub fn has_changes(&self) -> bool {
        self.manifest_changed
            || !self.skill_ops.is_empty()
            || self.gitignore_plan != GitignorePlan::None
            || self
                .mcp
                .as_ref()
                .is_some_and(crate::mcp::plan::Plan::has_changes)
    }
}

/// Plans a mutation purely in memory with zero disk writes (Phase 1).
pub fn plan_mutation(
    project_root: &Path,
    catalog: &Catalog,
    intent: &MutationIntent,
) -> Result<PlannedMutation, AppError> {
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let protected = catalog.protected_paths(home.as_deref());
    plan_mutation_with_protected(project_root, catalog, intent, &protected)
}

/// Pure testable variant of [`plan_mutation`] with explicit protected paths.
pub fn plan_mutation_with_protected(
    project_root: &Path,
    catalog: &Catalog,
    intent: &MutationIntent,
    protected: &[PathBuf],
) -> Result<PlannedMutation, AppError> {
    let registry = match intent {
        MutationIntent::ReconcileItem { registry_path, .. } => registry_path.as_deref(),
        MutationIntent::DisableMissingMcp { registry_path, .. }
        | MutationIntent::ReconcilePresetPair { registry_path, .. } => {
            Some(registry_path.as_path())
        }
        _ => None,
    };
    let snapshot = DraftSnapshot::load(project_root, catalog, registry, protected)?;
    plan_intent(&snapshot, catalog, intent, protected, false)
}

/// Observations shared by both interactive frontends until an explicit reload.
pub struct DraftSnapshot {
    manifest: Manifest,
    state: ProjectState,
    ledger: StateLedger,
    toml_snapshot: Option<[u8; 32]>,
    ledger_snapshot: Option<[u8; 32]>,
    native: Option<(PathBuf, crate::mcp::plan::Snapshot)>,
}

impl DraftSnapshot {
    pub fn load(
        root: &Path,
        catalog: &Catalog,
        registry: Option<&Path>,
        protected: &[PathBuf],
    ) -> Result<Self, AppError> {
        let toml_snapshot = config::snapshot_hash(&Manifest::path_in(root))?;
        let manifest = Manifest::load(root)?;
        let (ledger, ledger_snapshot) = StateLedger::read_snapshot(root, protected)?;
        let native = registry
            .map(|path| {
                crate::mcp::plan::Snapshot::load(root, path, catalog, protected)
                    .map(|snapshot| (path.to_owned(), snapshot))
            })
            .transpose()?;
        let mcp_presets = known_mcp_presets(native.as_ref().map(|(_, n)| &n.registry));
        let state = evaluate_project_with_known_mcp_presets(
            root,
            catalog,
            &manifest,
            &ledger,
            &mcp_presets,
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

    pub fn draft(
        &self,
        catalog: &Catalog,
        edits: &[MutationIntent],
        protected: &[PathBuf],
    ) -> Result<PlannedMutation, AppError> {
        if let [
            intent @ (MutationIntent::ReconcileItem { .. }
            | MutationIntent::SetGitignore { .. }
            | MutationIntent::ReconcilePresetPair { .. }
            | MutationIntent::DisableMissingMcp { .. }),
        ] = edits
        {
            return plan_intent(self, catalog, intent, protected, true);
        }
        let batch = MutationIntent::Batch(edits.to_vec());
        let intent = match &self.native {
            Some((registry_path, _)) => MutationIntent::Combined {
                skills: Box::new(batch),
                registry_path: registry_path.clone(),
            },
            None => batch,
        };
        plan_intent(self, catalog, &intent, protected, true)
    }
}

fn plan_intent(
    snapshot: &DraftSnapshot,
    catalog: &Catalog,
    intent: &MutationIntent,
    protected: &[PathBuf],
    interactive: bool,
) -> Result<PlannedMutation, AppError> {
    let project_root = &snapshot.state.project_root;
    let canonical_root = canonicalize_project_root(project_root)?;
    let toml_path = Manifest::path_in(project_root);
    let ledger_path = StateLedger::path_in(project_root);
    let ledger = &snapshot.ledger;
    let initial_manifest = &snapshot.manifest;
    let initial_state = &snapshot.state;
    let toml_snapshot = snapshot.toml_snapshot;
    let mut hard_blockers = Vec::new();
    let mut confirmable_blockers = Vec::new();
    let mut warnings = Vec::new();

    let mcp_only = matches!(intent, MutationIntent::DisableMissingMcp { .. });
    // Validate all persisted pending_cleanup records up front before touching disk.
    for rec in ledger.pending_cleanup.iter().filter(|_| !mcp_only) {
        if let Err(hb) = rec.resolve_path(project_root, protected) {
            hard_blockers.push(hb);
        }
    }

    // Validate core metadata path containment up front.
    for meta_path in [
        toml_path.clone(),
        ledger_path,
        project_root.join(".gitignore"),
    ] {
        if let Err(hb) = check_containment(&meta_path, &canonical_root, protected) {
            hard_blockers.push(hb);
        }
    }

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
    let unresolved_intent = !options.hard_blockers.is_empty();
    hard_blockers.append(&mut options.hard_blockers);

    let mut normalized_initial = initial_manifest.clone();
    normalized_initial.normalize();
    target_manifest.normalize();
    let manifest_changed =
        normalized_initial != target_manifest || (options.init && !manifest_exists);

    let target_state = if target_manifest == *initial_manifest {
        initial_state.clone()
    } else {
        let mcp_presets = known_mcp_presets(snapshot.registry());
        evaluate_project_with_known_mcp_presets(
            project_root,
            catalog,
            &target_manifest,
            ledger,
            &mcp_presets,
        )?
    };

    // Validate all active target directories and recorded ledger links before planning ops.
    for dir in target_state.active_target_dirs.iter().filter(|_| !mcp_only) {
        if let Err(hb) = validate_relative_path(Path::new(dir)) {
            hard_blockers.push(hb);
        }
    }
    for (skill_name, dep) in ledger.deployed.iter().filter(|_| !mcp_only) {
        if let Err(hb) = validate_skill_name(skill_name) {
            hard_blockers.push(hb);
        }
        for link in &dep.links {
            if let Err(hb) = validate_relative_path(Path::new(link)) {
                hard_blockers.push(hb);
                continue;
            }
            if let Err(hb) = check_containment(&project_root.join(link), &canonical_root, protected)
            {
                hard_blockers.push(hb);
            }
        }
    }

    if !target_state.missing_presets.is_empty() {
        let missing_list: Vec<_> = target_state.missing_presets.iter().cloned().collect();
        warnings.push(format!(
            "Missing Preset(s) in local Skills Manager catalog: {}; passive stale cleanup and override pruning are deferred",
            missing_list.join(", ")
        ));
    }

    let (skill_scope, mcp_scope) = match intent {
        MutationIntent::ReconcileItem {
            kind, id, enabled, ..
        } => {
            let ids = match kind {
                Kind::Skill | Kind::McpServer => BTreeSet::from([id.clone()]),
                Kind::SkillPreset => initial_state
                    .preset_members
                    .get(id)
                    .cloned()
                    .unwrap_or_default(),
                Kind::McpPreset => snapshot
                    .registry()
                    .and_then(registry::RegistryLoad::registry)
                    .and_then(|registry| registry.presets.get(id))
                    .map(|preset| preset.members.iter().cloned().collect())
                    .unwrap_or_default(),
            };
            match kind {
                Kind::Skill | Kind::SkillPreset => {
                    if enabled.is_none() {
                        options.update_skills.extend(ids.iter().cloned());
                    }
                    (Some(ids), None)
                }
                Kind::McpServer | Kind::McpPreset => (Some(BTreeSet::new()), Some(ids)),
            }
        }
        MutationIntent::ReconcilePresetPair {
            skill_name,
            mcp_id,
            enabled,
            ..
        } => {
            let skills = initial_state
                .preset_members
                .get(skill_name)
                .cloned()
                .unwrap_or_default();
            if enabled.is_none() {
                options.update_skills.extend(skills.iter().cloned());
            }
            (
                Some(skills),
                Some(
                    snapshot
                        .registry()
                        .and_then(registry::RegistryLoad::registry)
                        .and_then(|registry| registry.presets.get(mcp_id))
                        .map(|preset| preset.members.clone())
                        .unwrap_or_default(),
                ),
            )
        }
        MutationIntent::SetGitignore { .. } | MutationIntent::DisableMissingMcp { .. } => {
            (Some(BTreeSet::new()), None)
        }
        _ => (None, None),
    };
    let mut skill_ops = Vec::new();
    let all_eligible_dirs: BTreeSet<String> = target_state
        .agents
        .iter()
        .map(|a| a.target_dir.clone())
        .collect();

    for (name, skill) in &target_state.skills {
        if skill_scope.as_ref().is_some_and(|ids| !ids.contains(name)) {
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
                    &canonical_root,
                    protected,
                    &canonical_dest,
                    skill,
                    &mut hard_blockers,
                    &mut confirmable_blockers,
                )?;

                let kind = if reasons.contains(&RepairReason::MissingCanonicalDir) {
                    let lib = skill.catalog_entry.as_ref().expect("in_lib");
                    let central_hash = compute_central_hash(skill, &lib.path)?;
                    SkillOpKind::CopyAndRecord {
                        src_dir: lib.path.clone(),
                        central_hash,
                    }
                } else if reasons.contains(&RepairReason::AdoptFreshClone) {
                    let central_hash = skill.central_hash.clone().expect("central_hash");
                    SkillOpKind::AdoptAndRecord { central_hash }
                } else if reasons.contains(&RepairReason::LedgerHashRepair) {
                    let central_hash = skill.central_hash.clone().expect("central_hash");
                    SkillOpKind::RepairHashAndLinks { central_hash }
                } else {
                    SkillOpKind::ReconcileLinksOnly
                };

                skill_ops.push(PlannedSkillOp {
                    skill: name.clone(),
                    kind,
                    desired_links: skill.desired_links.clone(),
                    obsolete_links: skill.obsolete_links.iter().cloned().collect(),
                    foreign_links_to_replace: skill.foreign_links.iter().cloned().collect(),
                });
            }
            SkillStatus::ConflictUnmanaged => {
                check_enabled_paths(
                    project_root,
                    &canonical_root,
                    protected,
                    &canonical_dest,
                    skill,
                    &mut hard_blockers,
                    &mut confirmable_blockers,
                )?;
                confirmable_blockers.push(ConfirmableBlocker::UnmanagedCanonicalCollision {
                    skill: name.clone(),
                    path: canonical_dest.clone(),
                    live_hash: skill.live_hash.clone().unwrap_or_default(),
                });
                if let Some(git_path) = &skill.embedded_git {
                    confirmable_blockers.push(ConfirmableBlocker::EmbeddedGitRepo {
                        skill: name.clone(),
                        path: canonical_dest,
                        git_path: git_path.clone(),
                    });
                }

                let lib = skill.catalog_entry.as_ref().expect("in_lib");
                let central_hash = compute_central_hash(skill, &lib.path)?;
                skill_ops.push(PlannedSkillOp {
                    skill: name.clone(),
                    kind: SkillOpKind::CopyAndRecord {
                        src_dir: lib.path.clone(),
                        central_hash,
                    },
                    desired_links: skill.desired_links.clone(),
                    obsolete_links: skill.obsolete_links.iter().cloned().collect(),
                    foreign_links_to_replace: skill.foreign_links.iter().cloned().collect(),
                });
            }
            SkillStatus::EnabledOutdated | SkillStatus::EnabledModified => {
                let should_update = options.update_all || options.update_skills.contains(name);
                let links_need_sync = !skill.missing_links.is_empty()
                    || !skill.foreign_links.is_empty()
                    || !skill.obsolete_links.is_empty()
                    || skill.recorded_links != skill.desired_links;

                if should_update {
                    check_enabled_paths(
                        project_root,
                        &canonical_root,
                        protected,
                        &canonical_dest,
                        skill,
                        &mut hard_blockers,
                        &mut confirmable_blockers,
                    )?;
                    if matches!(skill.status, SkillStatus::EnabledModified) {
                        confirmable_blockers.push(ConfirmableBlocker::LocalEditLoss {
                            skill: name.clone(),
                            path: canonical_dest.clone(),
                            live_hash: skill.live_hash.clone().unwrap_or_default(),
                        });
                    }
                    if let Some(git_path) = &skill.embedded_git {
                        confirmable_blockers.push(ConfirmableBlocker::EmbeddedGitRepo {
                            skill: name.clone(),
                            path: canonical_dest,
                            git_path: git_path.clone(),
                        });
                    }
                    let lib = skill.catalog_entry.as_ref().expect("in_lib");
                    let central_hash = compute_central_hash(skill, &lib.path)?;
                    skill_ops.push(PlannedSkillOp {
                        skill: name.clone(),
                        kind: SkillOpKind::CopyAndRecord {
                            src_dir: lib.path.clone(),
                            central_hash,
                        },
                        desired_links: skill.desired_links.clone(),
                        obsolete_links: skill.obsolete_links.iter().cloned().collect(),
                        foreign_links_to_replace: skill.foreign_links.iter().cloned().collect(),
                    });
                } else if links_need_sync {
                    check_enabled_paths(
                        project_root,
                        &canonical_root,
                        protected,
                        &canonical_dest,
                        skill,
                        &mut hard_blockers,
                        &mut confirmable_blockers,
                    )?;
                    skill_ops.push(PlannedSkillOp {
                        skill: name.clone(),
                        kind: SkillOpKind::ReconcileLinksOnly,
                        desired_links: skill.desired_links.clone(),
                        obsolete_links: skill.obsolete_links.iter().cloned().collect(),
                        foreign_links_to_replace: skill.foreign_links.iter().cloned().collect(),
                    });
                }
            }
            SkillStatus::Stale { on_disk } => {
                let explicit_disable = options.explicit_disable_targets.contains(name);
                if target_state.any_missing_preset && !explicit_disable {
                    warnings.push(format!(
                        "Deferred stale cleanup for '{name}' because enabled preset(s) are missing from catalog"
                    ));
                } else {
                    if let Err(hb) = check_containment(&canonical_dest, &canonical_root, protected)
                    {
                        hard_blockers.push(hb);
                    }
                    let mut links_to_unlink = skill.recorded_links.clone();
                    for dir in &target_state.active_target_dirs {
                        let rel = format!("{dir}/{name}");
                        if let Err(hb) =
                            check_containment(&project_root.join(&rel), &canonical_root, protected)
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
                        if let Some(git_path) = &skill.embedded_git {
                            confirmable_blockers.push(ConfirmableBlocker::EmbeddedGitRepo {
                                skill: name.clone(),
                                path: canonical_dest,
                                git_path: git_path.clone(),
                            });
                        }
                    }

                    skill_ops.push(PlannedSkillOp {
                        skill: name.clone(),
                        kind: SkillOpKind::GuardedRemove {
                            on_disk: *on_disk,
                            links_to_unlink,
                        },
                        desired_links: BTreeSet::new(),
                        obsolete_links: BTreeSet::new(),
                        foreign_links_to_replace: BTreeSet::new(),
                    });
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
        if !ledger.deployed.contains_key(name)
            && !target_state.effective_enabled.contains(name)
            && validate_skill_name(name).is_ok()
        {
            let mut dangling = BTreeSet::new();
            for dir in &all_eligible_dirs {
                let rel = format!("{dir}/{name}");
                let abs = project_root.join(&rel);
                if let Err(hb) = check_containment(&abs, &canonical_root, protected) {
                    hard_blockers.push(hb);
                    continue;
                }
                if is_managed_symlink(&abs, project_root, name)? {
                    dangling.insert(rel);
                }
            }
            if !dangling.is_empty() {
                skill_ops.push(PlannedSkillOp {
                    skill: name.clone(),
                    kind: SkillOpKind::UnlinkDanglingOnly {
                        links_to_unlink: dangling,
                    },
                    desired_links: BTreeSet::new(),
                    obsolete_links: BTreeSet::new(),
                    foreign_links_to_replace: BTreeSet::new(),
                });
            }
        }
    }

    let mcp = match intent {
        MutationIntent::Combined { registry_path, .. } => {
            Some(if let Some((path, native)) = &snapshot.native {
                native.plan(path, &target_manifest, catalog)
            } else {
                crate::mcp::plan::plan(
                    project_root,
                    registry_path,
                    &target_manifest,
                    catalog,
                    protected,
                )
            })
        }
        MutationIntent::DisableMissingMcp { kind, ids, .. } => {
            let (path, native) = snapshot.native.as_ref().ok_or_else(|| AppError::McpApply {
                reason: "MCP registry is unavailable".into(),
            })?;
            let scope = if *kind == Kind::McpPreset {
                native.cleanup_scope(&target_manifest, catalog)
            } else {
                ids.clone()
            };
            Some(native.plan_scoped(path, &target_manifest, catalog, Some(&scope)))
        }
        MutationIntent::ReconcileItem {
            kind: Kind::McpServer | Kind::McpPreset,
            ..
        }
        | MutationIntent::ReconcilePresetPair { .. } => {
            let (path, native) = snapshot.native.as_ref().ok_or_else(|| AppError::McpApply {
                reason: "MCP registry is unavailable".into(),
            })?;
            Some(native.plan_scoped(path, &target_manifest, catalog, mcp_scope.as_ref()))
        }
        _ => None,
    };
    if let Some(plan) = &mcp {
        hard_blockers.extend(
            plan.blockers
                .iter()
                .cloned()
                .map(|reason| HardBlocker::Mcp { reason }),
        );
        confirmable_blockers.extend(plan.confirmable_blockers());
        warnings.extend(plan.warnings.iter().cloned());
    }
    let has_managed_block = has_managed_gitignore_block(project_root, protected);
    let has_managed_state = !target_state.effective_enabled.is_empty()
        || !ledger.deployed.is_empty()
        || has_managed_block
        || manifest_changed
        || !skill_ops.is_empty()
        || mcp
            .as_ref()
            .is_some_and(crate::mcp::plan::Plan::has_changes);

    let gitignore_plan = options.gitignore.unwrap_or({
        if !mcp_only && (target_manifest.gitignore || has_managed_block) && has_managed_state {
            GitignorePlan::Sync
        } else {
            GitignorePlan::None
        }
    });
    if gitignore_plan == GitignorePlan::Sync
        && mcp
            .as_ref()
            .is_some_and(crate::mcp::plan::Plan::has_changes)
        && let Err(error) = crate::git::mcp_ignore_entries(project_root, protected)
    {
        hard_blockers.push(HardBlocker::Mcp {
            reason: error.to_string(),
        });
    }

    dedup_preserve_order(&mut hard_blockers);
    dedup_preserve_order(&mut confirmable_blockers);

    Ok(PlannedMutation {
        intent: intent.clone(),
        toml_snapshot,
        ledger_snapshot: snapshot.ledger_snapshot,
        initial_manifest: initial_manifest.clone(),
        initial_state: initial_state.clone(),
        unresolved_intent,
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
    catalog: &'a Catalog,
    ledger: &'a StateLedger,
    initial_state: &'a ProjectState,
    manifest_exists: bool,
}

fn known_mcp_presets(registry: Option<&registry::RegistryLoad>) -> BTreeSet<String> {
    registry
        .and_then(registry::RegistryLoad::registry)
        .map(registry::Registry::preset_keys)
        .unwrap_or_default()
}

fn apply_intent(
    intent: &MutationIntent,
    target_manifest: &mut Manifest,
    context: &IntentContext<'_>,
    options: &mut MutationOptions,
) -> Result<(), AppError> {
    let mcp_presets = known_mcp_presets(context.registry);
    let covered_by_preset = |manifest: &Manifest, name: &str| {
        manifest.presets.enabled_keys().any(|preset| {
            context.catalog.find_preset(preset).is_some()
                && context
                    .initial_state
                    .preset_members
                    .get(preset)
                    .is_some_and(|members| members.contains(name))
        })
    };
    let enabled = |manifest: &Manifest, name: &str, covered: bool| {
        (covered || manifest.skills.is_enabled(name)) && !manifest.skills.is_disabled(name)
    };
    let is_missing_preset = |preset: &str| {
        context.catalog.find_preset(preset).is_none() && !mcp_presets.contains(preset)
    };

    match intent {
        MutationIntent::Init => options.init = true,
        MutationIntent::EnableSkills(names) => {
            for name in names {
                if let Err(hb) = validate_skill_name(name) {
                    options.hard_blockers.push(hb);
                    continue;
                }
                if context.catalog.find_skill(name).is_none() {
                    options
                        .hard_blockers
                        .push(HardBlocker::MissingSkill { name: name.clone() });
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
            for preset_name in names {
                if context.catalog.find_preset(preset_name).is_none() {
                    options.hard_blockers.push(HardBlocker::MissingPreset {
                        name: preset_name.clone(),
                    });
                    continue;
                }
                target_manifest.presets.enable(preset_name.clone());
            }
        }
        MutationIntent::DisablePresets(names) => {
            let remove_set: HashSet<&str> = names.iter().map(String::as_str).collect();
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
                    if let Some(members) = context.initial_state.preset_members.get(preset_name) {
                        remaining_covered.extend(members.iter().cloned());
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
                let action = match (kind.member_kind().is_some(), enabled) {
                    (false, true) => SelectionAction::Enable,
                    (false, false) => SelectionAction::Disable,
                    (true, true) => SelectionAction::EnablePreset,
                    (true, false) => SelectionAction::DisablePreset,
                };
                let edit = match kind {
                    Kind::Skill | Kind::SkillPreset => action.skill_intent(vec![id.clone()]),
                    Kind::McpServer | Kind::McpPreset => MutationIntent::McpSelection {
                        change: action.mcp_change(id.clone()),
                        registry_path: registry_path.clone().ok_or_else(|| AppError::McpApply {
                            reason: "MCP registry is unavailable".into(),
                        })?,
                    },
                };
                apply_intent(&edit, target_manifest, context, options)?;
            }
        }
        MutationIntent::ReconcilePresetPair {
            skill_name,
            mcp_id,
            enabled,
            registry_path,
        } => {
            let matching = context.catalog.find_preset(skill_name).is_some()
                && context
                    .registry
                    .and_then(registry::RegistryLoad::registry)
                    .is_some_and(|registry| {
                        registry.presets.contains_key(mcp_id)
                            && registry.preset_key(mcp_id) == skill_name.as_str()
                    });
            if !matching {
                options.hard_blockers.push(HardBlocker::StaleSnapshot {
                    changed_file: registry_path.display().to_string(),
                });
            } else if let Some(enabled) = enabled {
                let intent = if *enabled {
                    MutationIntent::EnablePresets(vec![skill_name.clone()])
                } else {
                    MutationIntent::DisablePresets(vec![skill_name.clone()])
                };
                apply_intent(&intent, target_manifest, context, options)?;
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
            for key in keys {
                if let Err(error) = ensure_agent_eligible(context.catalog, key) {
                    if !context.interactive {
                        return Err(error);
                    }
                    options
                        .hard_blockers
                        .push(HardBlocker::UnavailableSelection {
                            reason: error.to_string(),
                        });
                    continue;
                }
                target_manifest.agents.disable(key.clone());
            }
        }
        MutationIntent::EnableAgents(keys) => {
            for key in keys {
                if let Err(error) = ensure_agent_eligible(context.catalog, key) {
                    if !context.interactive {
                        return Err(error);
                    }
                    options
                        .hard_blockers
                        .push(HardBlocker::UnavailableSelection {
                            reason: error.to_string(),
                        });
                    continue;
                }
                target_manifest.agents.remove(key);
            }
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
                .map(|registry| registry.missing_enabled(target_manifest, context.catalog, *kind));
            if ids.is_empty() || current.as_ref() != Some(ids) {
                options.hard_blockers.push(HardBlocker::StaleSnapshot {
                    changed_file: registry_path.display().to_string(),
                });
            } else {
                for id in ids {
                    let change = if *kind == Kind::McpPreset {
                        commands::SelectionChange::DisablePreset(id.clone())
                    } else {
                        commands::SelectionChange::DisableServer(id.clone())
                    };
                    commands::apply_selection(target_manifest, &change);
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
                        _ => error.to_string(),
                    };
                    options.hard_blockers.push(HardBlocker::Mcp { reason });
                }
            } else {
                commands::change_selection(target_manifest, change, registry_path)?;
            }
        }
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
) -> Result<(), AppError> {
    let registry = registry::load(registry_path)?;
    let enabling = matches!(
        action,
        SelectionAction::Enable | SelectionAction::EnablePreset
    );
    let presets = matches!(
        action,
        SelectionAction::EnablePreset | SelectionAction::DisablePreset
    );
    let mut skills = Vec::new();
    let mut mcp = Vec::new();
    for name in names {
        let in_skills = if presets {
            context.catalog.find_preset(name).is_some()
                || (!enabling && manifest.presets.is_enabled(name))
        } else {
            context.catalog.find_skill(name).is_some()
                || (!enabling && context.initial_state.skills.contains_key(name))
        };
        let in_registry = registry.as_ref().is_some_and(|registry| {
            if presets {
                registry.resolve_preset_id(name).is_some()
            } else {
                registry.resolve_server_id(name).is_some()
                    || (!enabling
                        && manifest.presets.enabled_keys().any(|key| {
                            registry
                                .resolve_preset_id(key)
                                .and_then(|id| registry.presets.get(id))
                                .is_some_and(|preset| preset.members.contains(name))
                        }))
            }
        });
        let configured_mcp = if presets {
            manifest.presets.is_enabled(name) && context.catalog.find_preset(name).is_none()
        } else {
            manifest.mcps.contains(name)
                || registry.as_ref().is_some_and(|registry| {
                    registry
                        .resolve_server_id(name)
                        .is_some_and(|id| manifest.mcps.contains(registry.server_key(id)))
                })
        };
        let in_mcp = in_registry || (!enabling && configured_mcp);

        if in_skills || (!enabling && !in_mcp) {
            skills.push(name.clone());
        }
        if in_mcp {
            mcp.push(action.mcp_change(name.clone()));
        }
        if enabling && !in_skills && !in_mcp {
            options.hard_blockers.push(HardBlocker::UnknownSelection {
                kind: if presets {
                    "preset"
                } else {
                    "skill or MCP server"
                },
                name: name.clone(),
            });
        }
    }
    if !skills.is_empty() {
        apply_intent(&action.skill_intent(skills), manifest, context, options)?;
    }
    commands::change_selections_from_registry(manifest, &mcp, registry.as_ref(), registry_path)
}

fn ensure_agent_eligible(catalog: &Catalog, key: &str) -> Result<(), AppError> {
    let Some(agent) = catalog.find_agent(key) else {
        return Err(AppError::AgentNotEligible {
            agent: key.to_string(),
            reason: "agent key not found in Skills Manager catalog".to_string(),
        });
    };
    if !agent.installed && !crate::mcp::agent_installed_for_mcp(agent) {
        return Err(AppError::AgentNotEligible {
            agent: key.to_string(),
            reason: "agent is not installed".to_string(),
        });
    }
    if !agent.enabled {
        return Err(AppError::AgentNotEligible {
            agent: key.to_string(),
            reason: "agent is disabled globally in Skills Manager".to_string(),
        });
    }
    if crate::mcp::paths::Target::ALL
        .iter()
        .any(|target| target.agent_key() == key)
    {
        return Ok(());
    }
    let rel = agent
        .project_relative_skills_dir
        .as_deref()
        .map(|s| s.trim_matches('/'));
    match rel {
        None | Some("") => Err(AppError::AgentNotEligible {
            agent: key.to_string(),
            reason: "agent has no project_relative_skills_dir".to_string(),
        }),
        Some(".agents/skills") => Err(AppError::AgentNotEligible {
            agent: key.to_string(),
            reason: "canonical '.agents/skills' agent cannot be disabled for symlinking"
                .to_string(),
        }),
        Some(_) => Ok(()),
    }
}

fn check_enabled_paths(
    project_root: &Path,
    canonical_root: &Path,
    protected: &[PathBuf],
    canonical_dest: &Path,
    skill: &EvaluatedSkill,
    hard_blockers: &mut Vec<HardBlocker>,
    confirmable_blockers: &mut Vec<ConfirmableBlocker>,
) -> Result<(), AppError> {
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

fn compute_central_hash(skill: &EvaluatedSkill, lib_path: &Path) -> Result<String, AppError> {
    if let Some(h) = &skill.central_hash {
        return Ok(h.clone());
    }
    hash_skill_dir(lib_path)
}

/// Computes a deterministic fingerprint for a foreign entry occupying a symlink target.
pub fn fingerprint_foreign_entry(path: &Path) -> Result<String, AppError> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| AppError::io(format!("inspecting foreign entry '{}'", path.display()), e))?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(path).map_err(|e| {
            AppError::io(format!("reading foreign symlink '{}'", path.display()), e)
        })?;
        Ok(format!("symlink:{}", target.to_string_lossy()))
    } else if meta.is_dir() {
        let h = hash_skill_dir(path)?;
        Ok(format!("dir:{h}"))
    } else {
        let bytes = fs::read(path)
            .map_err(|e| AppError::io(format!("reading foreign file '{}'", path.display()), e))?;
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(&bytes);
        let mut hex = String::with_capacity(64);
        for b in digest {
            hex.push_str(&format!("{b:02x}"));
        }
        Ok(format!("file:sha256:{hex}"))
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

    use crate::config::Manifest;
    use crate::error::{AppError, ConfirmableBlocker, HardBlocker};
    use crate::fs_ops::relative_symlink_target;
    use crate::hash::hash_skill_dir;
    use crate::ledger::{DeployedSkill, StateLedger};
    use crate::skills_manager::{AgentInfo, Catalog, PresetInfo, SkillInfo};

    use super::{MutationIntent, SkillOpKind, plan_mutation_with_protected};

    fn setup_catalog(lib: &Path) -> Catalog {
        let make = |name: &str, body: &str, presets: &[&str]| {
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
                presets: presets.iter().map(|s| s.to_string()).collect(),
                deployed_to: vec![],
            }
        };
        Catalog {
            agents: vec![AgentInfo {
                key: "codex".into(),
                display_name: "Codex".into(),
                installed: true,
                enabled: true,
                skills_dir: None,
                project_relative_skills_dir: Some(".codex/skills".into()),
                is_custom: false,
                category: None,
            }],
            presets: vec![PresetInfo {
                id: "p-rust".into(),
                name: "Rust".into(),
                description: None,
                icon: None,
                sort_order: 0,
                skill_count: 2,
                active: true,
            }],
            skills: vec![
                make("rust-best", "# Best\n", &["Rust"]),
                make("rust-review", "# Review\n", &["Rust"]),
                make("standalone", "# Standalone\n", &[]),
            ],
        }
    }

    #[test]
    fn enable_and_disable_follow_idempotent_effective_set_and_branch_b_rules() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();
        let catalog = setup_catalog(&lib);

        // Enable preset Rust
        let mut m = Manifest::default();
        m.presets.enable("Rust");
        m.save(&proj, &[]).unwrap();

        // Enable skill already covered by preset -> manifest no-op!
        let plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::EnableSkills(vec!["rust-best".into()]),
            &[],
        )
        .unwrap();
        assert!(!plan.manifest_changed);
        assert!(plan.target_manifest.skills.is_empty());
        assert!(!proj.join(".agents").exists()); // zero disk writes!

        // Disable skill covered by preset -> goes into skills as false
        let plan_dis = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::DisableSkills(vec!["rust-review".into()]),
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
        ledger
            .save(
                &crate::fs_ops::ProjectLock::try_acquire(&proj, &[]).unwrap(),
                &[],
            )
            .unwrap();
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
        ledger
            .save(
                &crate::fs_ops::ProjectLock::try_acquire(&proj, &[]).unwrap(),
                &[],
            )
            .unwrap();

        // Disabling Rust while MissingPreset remains preserves skills.disabled and defers stale cleanup!
        let plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::DisablePresets(vec!["Rust".into()]),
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
        l_clean
            .save(
                &crate::fs_ops::ProjectLock::try_acquire(&proj, &[]).unwrap(),
                &[],
            )
            .unwrap();
        let conflict_dir = proj.join(".agents/skills/rust-review");
        fs::create_dir_all(&conflict_dir).unwrap();
        fs::write(conflict_dir.join("SKILL.md"), "# Conflict!\n").unwrap();

        let preset_plan = plan_mutation_with_protected(
            &proj,
            &catalog,
            &MutationIntent::EnablePresets(vec!["Rust".into()]),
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
        assert!(missing_plan.hard_blockers.iter().any(|b| matches!(
            b,
            HardBlocker::MissingSkill { name } if name == "ghost"
        )));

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
        l_clean
            .save(
                &crate::fs_ops::ProjectLock::try_acquire(&proj, &[]).unwrap(),
                &[],
            )
            .unwrap();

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
        assert!(matches!(err, AppError::AgentNotEligible { .. }));
    }
}
