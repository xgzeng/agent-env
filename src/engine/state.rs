//! Pure project state evaluation against Catalog, Manifest, StateLedger, and disk.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::Manifest;
use crate::error::AppError;
use crate::fs_ops::is_managed_symlink;
use crate::git::{GitAwareness, inspect_git_awareness};
use crate::hash::{find_embedded_git, hash_skill_dir};
use crate::ledger::StateLedger;
use crate::skills_manager::{AgentInfo, Catalog, SkillInfo};

/// Specific repair reasons for [`SkillStatus::EnabledNeedRepair`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepairReason {
    MissingCanonicalDir,
    AdoptFreshClone,
    LedgerHashRepair,
    LinksOutOfSync {
        missing_links: Vec<String>,
        foreign_links: Vec<String>,
        obsolete_links: Vec<String>,
    },
}

/// Mutually exclusive primary skill classification (`02_DESIGN.md §4.3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillStatus {
    MissingFromLibrary,
    EnabledInSync,
    EnabledNeedRepair(Vec<RepairReason>),
    ConflictUnmanaged,
    EnabledOutdated,
    EnabledModified,
    Stale { on_disk: bool },
    DisabledOverride,
    Unmanaged,
    GlobalOnly,
    LibraryOnly,
}

impl SkillStatus {
    /// Returns `true` for any effectively enabled state (`Enabled (*)`, `Conflict`, or `MissingFromLibrary`).
    pub fn is_effectively_enabled(&self) -> bool {
        matches!(
            self,
            Self::MissingFromLibrary
                | Self::EnabledInSync
                | Self::EnabledNeedRepair(_)
                | Self::ConflictUnmanaged
                | Self::EnabledOutdated
                | Self::EnabledModified
        )
    }

    /// Returns `true` if the skill is drifted or needs repair.
    pub fn is_drifted_or_repair(&self) -> bool {
        matches!(
            self,
            Self::EnabledNeedRepair(_)
                | Self::ConflictUnmanaged
                | Self::EnabledOutdated
                | Self::EnabledModified
                | Self::MissingFromLibrary
                | Self::Stale { .. }
        )
    }

    /// Human-readable short badge label matching `02_DESIGN.md §4.3`.
    pub fn label(&self) -> &'static str {
        match self {
            Self::MissingFromLibrary => "Missing from Library",
            Self::EnabledInSync => "Enabled (In Sync)",
            Self::EnabledNeedRepair(_) => "Enabled (NeedRepair)",
            Self::ConflictUnmanaged => "Conflict (Unmanaged)",
            Self::EnabledOutdated => "Enabled (Outdated)",
            Self::EnabledModified => "Enabled (Modified)",
            Self::Stale { .. } => "Stale",
            Self::DisabledOverride => "Disabled (Override)",
            Self::Unmanaged => "Unmanaged",
            Self::GlobalOnly => "Global Only",
            Self::LibraryOnly => "Library Only",
        }
    }
}

/// Provenance explaining why a skill is enabled or overridden in the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillProvenance {
    ViaPresets(Vec<String>),
    Explicit,
    OverrideOff,
    None,
}

/// Evaluated state for an eligible non-canonical agent in the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentState {
    pub info: AgentInfo,
    pub target_dir: String,
    pub project_disabled: bool,
    pub dir_actively_linked: bool,
    pub shared_active_peers: Vec<String>,
}

/// Evaluated state for a single skill across library, manifest, ledger, and disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvaluatedSkill {
    pub name: String,
    pub status: SkillStatus,
    pub provenance: SkillProvenance,
    pub catalog_entry: Option<SkillInfo>,
    pub central_hash: Option<String>,
    pub deployed_hash: Option<String>,
    pub live_hash: Option<String>,
    pub embedded_git: Option<PathBuf>,
    pub is_global: bool,
    pub desired_links: BTreeSet<String>,
    pub recorded_links: BTreeSet<String>,
    pub missing_links: Vec<String>,
    pub foreign_links: Vec<String>,
    pub obsolete_links: Vec<String>,
}

/// Complete evaluated snapshot of a project's skills, presets, agents, and Git awareness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectState {
    pub project_root: PathBuf,
    pub resolved_presets: BTreeSet<String>,
    pub missing_presets: BTreeSet<String>,
    pub any_missing_preset: bool,
    pub preset_members: BTreeMap<String, BTreeSet<String>>,
    pub effective_enabled: BTreeSet<String>,
    pub active_target_dirs: BTreeSet<String>,
    pub agents: Vec<AgentState>,
    pub skills: BTreeMap<String, EvaluatedSkill>,
    pub git_awareness: GitAwareness,
}

impl ProjectState {
    /// Returns `true` iff `skill` is a member of at least one resolved enabled preset.
    pub fn covered_by_enabled_preset(&self, skill: &str) -> bool {
        self.resolved_presets.iter().any(|preset| {
            self.preset_members
                .get(preset)
                .is_some_and(|members| members.contains(skill))
        })
    }

    /// Returns all managed paths (canonical dirs + active/recorded symlinks) for Git inspection.
    pub fn managed_paths(&self) -> Vec<PathBuf> {
        let mut paths = BTreeSet::new();
        for skill in self.skills.values() {
            if skill.status.is_effectively_enabled()
                || matches!(skill.status, SkillStatus::Stale { .. })
            {
                paths.insert(
                    self.project_root
                        .join(".agents")
                        .join("skills")
                        .join(&skill.name),
                );
                for link in &skill.desired_links {
                    paths.insert(self.project_root.join(link));
                }
                for link in &skill.recorded_links {
                    paths.insert(self.project_root.join(link));
                }
            }
        }
        paths.into_iter().collect()
    }
}

/// Evaluates the complete project state purely against `catalog`, `manifest`, `ledger`, and disk.
pub fn evaluate_project(
    project_root: &Path,
    catalog: &Catalog,
    manifest: &Manifest,
    ledger: &StateLedger,
) -> Result<ProjectState, AppError> {
    evaluate_project_with_known_mcp_presets(
        project_root,
        catalog,
        manifest,
        ledger,
        &BTreeSet::new(),
    )
}

/// Evaluates project skill state while recognizing `known_mcp_presets` so MCP-only presets
/// stored in the unified `[presets]` table are not classified as missing skill presets.
pub fn evaluate_project_with_known_mcp_presets(
    project_root: &Path,
    catalog: &Catalog,
    manifest: &Manifest,
    ledger: &StateLedger,
    known_mcp_presets: &BTreeSet<String>,
) -> Result<ProjectState, AppError> {
    // 1. Preset resolution & membership map
    let mut preset_members: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for preset in &catalog.presets {
        preset_members.entry(preset.name.clone()).or_default();
    }
    for skill in &catalog.skills {
        for preset_name in &skill.presets {
            preset_members
                .entry(preset_name.clone())
                .or_default()
                .insert(skill.name.clone());
        }
        for preset_id in &skill.preset_ids {
            if let Some(preset) = catalog.presets.iter().find(|p| p.id == *preset_id) {
                preset_members
                    .entry(preset.name.clone())
                    .or_default()
                    .insert(skill.name.clone());
            }
        }
    }

    let mut resolved_presets = BTreeSet::new();
    let mut missing_presets = BTreeSet::new();
    for p in manifest.presets.enabled_keys() {
        if catalog.find_preset(p).is_some() {
            resolved_presets.insert(p.to_owned());
        } else if !known_mcp_presets.contains(p) {
            missing_presets.insert(p.to_owned());
        }
    }
    let any_missing_preset = !missing_presets.is_empty();

    // 2. Effective enabled skill set & preset coverage per skill
    let mut covering_presets: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut effective_enabled = BTreeSet::new();
    for preset_name in &resolved_presets {
        if let Some(members) = preset_members.get(preset_name) {
            for member in members {
                covering_presets
                    .entry(member.clone())
                    .or_default()
                    .push(preset_name.clone());
                effective_enabled.insert(member.clone());
            }
        }
    }
    for explicit in manifest.skills.enabled_keys() {
        effective_enabled.insert(explicit.to_owned());
    }
    for disabled in manifest.skills.disabled_keys() {
        effective_enabled.remove(disabled);
    }

    // 3. Eligible non-canonical agents & active_target_dirs (including shared-directory tracking)
    let disabled_agents: BTreeSet<&str> = manifest.agents.disabled_keys().collect();

    let mut eligible_agents: Vec<(&AgentInfo, String)> = Vec::new();
    let mut active_by_dir: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut active_target_dirs = BTreeSet::new();

    for agent in &catalog.agents {
        if !agent.enabled {
            continue;
        }
        if !agent.installed {
            if crate::mcp::agent_installed_for_mcp(agent) {
                // A CLI-only Antigravity install is available for MCP targeting.
                eligible_agents.push((agent, ".agents/skills".to_owned()));
            }
            continue;
        }
        let norm_dir = agent
            .project_relative_skills_dir
            .as_deref()
            .unwrap_or_default()
            .trim_matches('/')
            .to_string();
        if norm_dir.is_empty() || norm_dir == ".agents/skills" {
            if crate::mcp::paths::Target::ALL
                .iter()
                .any(|target| target.agent_key() == agent.key)
            {
                eligible_agents.push((agent, norm_dir));
            }
            continue;
        }
        if !disabled_agents.contains(agent.key.as_str()) {
            active_target_dirs.insert(norm_dir.clone());
            active_by_dir
                .entry(norm_dir.clone())
                .or_default()
                .push(agent.key.clone());
        }
        eligible_agents.push((agent, norm_dir));
    }

    let agents: Vec<AgentState> = eligible_agents
        .into_iter()
        .map(|(info, target_dir)| {
            let project_disabled = disabled_agents.contains(info.key.as_str());
            let peers = active_by_dir
                .get(&target_dir)
                .map(|keys| {
                    keys.iter()
                        .filter(|k| *k != &info.key)
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let dir_actively_linked = active_target_dirs.contains(&target_dir);
            AgentState {
                info: info.clone(),
                target_dir,
                project_disabled,
                dir_actively_linked,
                shared_active_peers: peers,
            }
        })
        .collect();

    // 4. Skill universe (catalog + manifest + ledger + local .agents/skills excluding exact pending_cleanup paths)
    let mut skill_names = BTreeSet::new();
    for s in &catalog.skills {
        skill_names.insert(s.name.clone());
    }
    for s in &effective_enabled {
        skill_names.insert(s.clone());
    }
    for s in manifest.skills.disabled_keys() {
        skill_names.insert(s.to_owned());
    }
    for s in ledger.deployed.keys() {
        skill_names.insert(s.clone());
    }

    let pending_cleanup_paths: BTreeSet<PathBuf> = ledger
        .pending_cleanup
        .iter()
        .filter_map(|rec| rec.resolve_path(project_root, &[]).ok())
        .collect();

    let local_skills_dir = project_root.join(".agents").join("skills");
    let mut local_unmanaged_candidates = BTreeSet::new();
    if let Ok(read_dir) = fs::read_dir(&local_skills_dir) {
        for entry in read_dir.flatten() {
            let path = entry.path();
            if pending_cleanup_paths.contains(&path) {
                continue;
            }
            if let Some(name) = entry.file_name().to_str() {
                let is_dir = fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
                if is_dir && path.join("SKILL.md").is_file() {
                    local_unmanaged_candidates.insert(name.to_string());
                    skill_names.insert(name.to_string());
                }
            }
        }
    }

    // 5. Evaluate each skill per the mutually exclusive truth table
    let mut skills = BTreeMap::new();
    for name in skill_names {
        let in_eff = effective_enabled.contains(&name);
        let catalog_entry = catalog.find_skill(&name).cloned();
        let in_lib = catalog_entry.is_some();
        let deployed_entry = ledger.deployed.get(&name);
        let in_ledger = deployed_entry.is_some();
        let deployed_hash = deployed_entry.map(|d| d.content_hash.clone());
        let recorded_links: BTreeSet<String> = deployed_entry
            .map(|d| d.links.iter().cloned().collect())
            .unwrap_or_default();

        let canonical_dir = local_skills_dir.join(&name);
        let meta = fs::symlink_metadata(&canonical_dir).ok();
        let on_disk = meta.is_some();
        let on_disk_is_real_dir = meta.as_ref().is_some_and(|m| m.is_dir());

        let (live_hash, embedded_git) = if on_disk {
            if on_disk_is_real_dir {
                (
                    Some(hash_skill_dir(&canonical_dir)?),
                    find_embedded_git(&canonical_dir)?,
                )
            } else {
                (Some("non-dir-entry".to_string()), None)
            }
        } else {
            (None, None)
        };

        // Compute central_hash lazily only when needed for comparison or ledger tracking.
        let central_hash = if let Some(lib) = &catalog_entry
            && ((in_eff && on_disk) || (in_ledger && on_disk))
            && fs::symlink_metadata(&lib.path).is_ok_and(|m| m.is_dir())
        {
            Some(hash_skill_dir(&lib.path)?)
        } else {
            None
        };

        let desired_links: BTreeSet<String> = if in_eff {
            active_target_dirs
                .iter()
                .map(|dir| format!("{dir}/{name}"))
                .collect()
        } else {
            BTreeSet::new()
        };

        let mut missing_links = Vec::new();
        let mut foreign_links = Vec::new();
        let mut obsolete_links = Vec::new();

        if in_eff {
            for rel in &desired_links {
                let abs = project_root.join(rel);
                match fs::symlink_metadata(&abs) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        missing_links.push(rel.clone());
                    }
                    Err(e) => {
                        return Err(AppError::io(
                            format!("inspecting symlink '{}'", abs.display()),
                            e,
                        ));
                    }
                    Ok(_) => {
                        if !is_managed_symlink(&abs, project_root, &name)? {
                            foreign_links.push(rel.clone());
                        }
                    }
                }
            }
            for rec in &recorded_links {
                if !desired_links.contains(rec) {
                    obsolete_links.push(rec.clone());
                }
            }
        }

        let links_ok = in_eff
            && missing_links.is_empty()
            && foreign_links.is_empty()
            && obsolete_links.is_empty()
            && recorded_links == desired_links;

        let covered = covering_presets.contains_key(&name);
        let is_disabled_override =
            !in_eff && manifest.skills.is_disabled(&name) && (covered || any_missing_preset);

        let status = if in_eff && !in_lib {
            SkillStatus::MissingFromLibrary
        } else if in_eff && in_lib {
            if !on_disk {
                let mut reasons = vec![RepairReason::MissingCanonicalDir];
                if !foreign_links.is_empty() || !obsolete_links.is_empty() {
                    reasons.push(RepairReason::LinksOutOfSync {
                        missing_links: missing_links.clone(),
                        foreign_links: foreign_links.clone(),
                        obsolete_links: obsolete_links.clone(),
                    });
                }
                SkillStatus::EnabledNeedRepair(reasons)
            } else {
                let live = live_hash.as_deref().unwrap_or("");
                let central = central_hash.as_deref().unwrap_or("__missing_central_dir__");
                if !in_ledger {
                    if live == central {
                        let mut reasons = vec![RepairReason::AdoptFreshClone];
                        if !links_ok {
                            reasons.push(RepairReason::LinksOutOfSync {
                                missing_links: missing_links.clone(),
                                foreign_links: foreign_links.clone(),
                                obsolete_links: obsolete_links.clone(),
                            });
                        }
                        SkillStatus::EnabledNeedRepair(reasons)
                    } else {
                        SkillStatus::ConflictUnmanaged
                    }
                } else {
                    let dep_hash = deployed_hash.as_deref().unwrap_or("");
                    if live == central && dep_hash == central && links_ok {
                        SkillStatus::EnabledInSync
                    } else if live == central && dep_hash != central {
                        let mut reasons = vec![RepairReason::LedgerHashRepair];
                        if !links_ok {
                            reasons.push(RepairReason::LinksOutOfSync {
                                missing_links: missing_links.clone(),
                                foreign_links: foreign_links.clone(),
                                obsolete_links: obsolete_links.clone(),
                            });
                        }
                        SkillStatus::EnabledNeedRepair(reasons)
                    } else if live == central && dep_hash == central && !links_ok {
                        SkillStatus::EnabledNeedRepair(vec![RepairReason::LinksOutOfSync {
                            missing_links: missing_links.clone(),
                            foreign_links: foreign_links.clone(),
                            obsolete_links: obsolete_links.clone(),
                        }])
                    } else if live != central && live == dep_hash {
                        SkillStatus::EnabledOutdated
                    } else {
                        SkillStatus::EnabledModified
                    }
                }
            }
        } else if !in_eff && in_ledger {
            SkillStatus::Stale { on_disk }
        } else if is_disabled_override {
            SkillStatus::DisabledOverride
        } else if !in_eff && !in_ledger && on_disk && local_unmanaged_candidates.contains(&name) {
            SkillStatus::Unmanaged
        } else if !in_eff
            && !in_ledger
            && !on_disk
            && catalog_entry
                .as_ref()
                .is_some_and(|s| !s.deployed_to.is_empty())
        {
            SkillStatus::GlobalOnly
        } else {
            SkillStatus::LibraryOnly
        };

        let provenance = if in_eff {
            if let Some(presets) = covering_presets.get(&name) {
                SkillProvenance::ViaPresets(presets.clone())
            } else {
                SkillProvenance::Explicit
            }
        } else if matches!(status, SkillStatus::DisabledOverride) {
            SkillProvenance::OverrideOff
        } else {
            SkillProvenance::None
        };

        let is_global = catalog_entry
            .as_ref()
            .is_some_and(|s| !s.deployed_to.is_empty());

        skills.insert(
            name.clone(),
            EvaluatedSkill {
                name,
                status,
                provenance,
                catalog_entry,
                central_hash,
                deployed_hash,
                live_hash,
                embedded_git,
                is_global,
                desired_links,
                recorded_links,
                missing_links,
                foreign_links,
                obsolete_links,
            },
        );
    }

    let mut state = ProjectState {
        project_root: project_root.to_path_buf(),
        resolved_presets,
        missing_presets,
        any_missing_preset,
        preset_members,
        effective_enabled,
        active_target_dirs,
        agents,
        skills,
        git_awareness: GitAwareness::NoManagedSkills,
    };

    state.git_awareness = inspect_git_awareness(project_root, &state.managed_paths());
    Ok(state)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use tempfile::TempDir;

    use crate::config::Manifest;
    use crate::fs_ops::{CleanupOp, PendingCleanup, relative_symlink_target};
    use crate::hash::hash_skill_dir;
    use crate::ledger::{DeployedSkill, StateLedger};
    use crate::skills_manager::{AgentInfo, Catalog, PresetInfo, SkillInfo};

    use super::{RepairReason, SkillProvenance, SkillStatus, evaluate_project};

    fn make_skill(
        lib_root: &Path,
        name: &str,
        body: &str,
        presets: &[&str],
        deployed_to: &[&str],
    ) -> SkillInfo {
        let dir = lib_root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), body).unwrap();
        SkillInfo {
            id: format!("id-{name}"),
            name: name.to_string(),
            description: Some(format!("Desc {name}")),
            path: dir,
            enabled: true,
            tags: vec![],
            source_type: Some("local".to_string()),
            source_ref: None,
            preset_ids: vec![],
            presets: presets.iter().map(|s| s.to_string()).collect(),
            deployed_to: deployed_to.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn evaluate_project_covers_all_11_statuses_shared_dirs_and_pending_cleanup_exclusion() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(proj.join(".agents/skills")).unwrap();
        fs::create_dir_all(proj.join(".codex/skills")).unwrap();
        fs::create_dir_all(proj.join(".trae/skills")).unwrap();

        let catalog = Catalog {
            agents: vec![
                AgentInfo {
                    key: "agents".into(),
                    display_name: "Universal".into(),
                    installed: true,
                    enabled: true,
                    skills_dir: None,
                    project_relative_skills_dir: Some(".agents/skills".into()),
                    is_custom: false,
                    category: None,
                },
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
                    key: "trae".into(),
                    display_name: "Trae".into(),
                    installed: true,
                    enabled: true,
                    skills_dir: None,
                    project_relative_skills_dir: Some(".trae/skills".into()),
                    is_custom: false,
                    category: None,
                },
                AgentInfo {
                    key: "trae_cn".into(),
                    display_name: "Trae CN".into(),
                    installed: true,
                    enabled: true,
                    skills_dir: None,
                    project_relative_skills_dir: Some(".trae/skills".into()),
                    is_custom: false,
                    category: None,
                },
            ],
            presets: vec![PresetInfo {
                id: "p1".into(),
                name: "Rust".into(),
                description: None,
                icon: None,
                sort_order: 0,
                skill_count: 2,
                active: true,
            }],
            skills: vec![
                make_skill(&lib, "s-in-sync", "# Sync\n", &["Rust"], &["codex"]),
                make_skill(&lib, "s-missing-dir", "# MissingDir\n", &[], &[]),
                make_skill(&lib, "s-adopt", "# Adopt\n", &[], &[]),
                make_skill(&lib, "s-ledger-repair", "# Repair\n", &[], &[]),
                make_skill(&lib, "s-link-repair", "# LinkRepair\n", &[], &[]),
                make_skill(&lib, "s-conflict", "# Conflict\n", &[], &[]),
                make_skill(&lib, "s-outdated", "# Outdated v2\n", &[], &[]),
                make_skill(&lib, "s-modified", "# Modified\n", &[], &[]),
                make_skill(&lib, "s-override", "# Override\n", &["Rust"], &[]),
                make_skill(&lib, "s-global", "# Global\n", &[], &["codex"]),
                make_skill(&lib, "s-library", "# Library\n", &[], &[]),
            ],
        };

        let mut manifest = Manifest::default();
        manifest.presets.enable("Rust");
        manifest.presets.enable("GhostPreset");
        for skill in [
            "s-missing-from-lib",
            "s-missing-dir",
            "s-adopt",
            "s-ledger-repair",
            "s-link-repair",
            "s-conflict",
            "s-outdated",
            "s-modified",
        ] {
            manifest.skills.enable(skill);
        }
        manifest.skills.disable("s-override");
        manifest.agents.disable("trae"); // trae_cn still keeps .trae/skills active!

        let mut ledger = StateLedger::default();
        let active_links = |name: &str| {
            vec![
                format!(".codex/skills/{name}"),
                format!(".trae/skills/{name}"),
            ]
        };
        let create_links = |name: &str| {
            for dir in [".codex/skills", ".trae/skills"] {
                let link_path = proj.join(dir).join(name);
                let target =
                    relative_symlink_target(&link_path, &proj.join(".agents/skills").join(name));
                symlink(target, link_path).unwrap();
            }
        };

        // 1. EnabledInSync (+ Global badge + via Rust provenance)
        let d_sync = proj.join(".agents/skills/s-in-sync");
        fs::create_dir_all(&d_sync).unwrap();
        fs::write(d_sync.join("SKILL.md"), "# Sync\n").unwrap();
        let h_sync = hash_skill_dir(&d_sync).unwrap();
        create_links("s-in-sync");
        ledger.deployed.insert(
            "s-in-sync".into(),
            DeployedSkill {
                content_hash: h_sync,
                deployed_at: "2026-12-02T01:00:00Z".into(),
                links: active_links("s-in-sync"),
            },
        );

        // 2. EnabledNeedRepair (1) MissingCanonicalDir: s-missing-dir not on disk
        // 3. EnabledNeedRepair (2) AdoptFreshClone: s-adopt on disk with matching hash, not in ledger
        let d_adopt = proj.join(".agents/skills/s-adopt");
        fs::create_dir_all(&d_adopt).unwrap();
        fs::write(d_adopt.join("SKILL.md"), "# Adopt\n").unwrap();

        // 4. EnabledNeedRepair (3) LedgerHashRepair: s-ledger-repair matches central, old ledger hash
        let d_rep = proj.join(".agents/skills/s-ledger-repair");
        fs::create_dir_all(&d_rep).unwrap();
        fs::write(d_rep.join("SKILL.md"), "# Repair\n").unwrap();
        create_links("s-ledger-repair");
        ledger.deployed.insert(
            "s-ledger-repair".into(),
            DeployedSkill {
                content_hash: "sha256:old".into(),
                deployed_at: "2026-12-02T01:00:00Z".into(),
                links: active_links("s-ledger-repair"),
            },
        );

        // 5. EnabledNeedRepair (4) LinksOutOfSync: s-link-repair missing .trae/skills link
        let d_lrep = proj.join(".agents/skills/s-link-repair");
        fs::create_dir_all(&d_lrep).unwrap();
        fs::write(d_lrep.join("SKILL.md"), "# LinkRepair\n").unwrap();
        let h_lrep = hash_skill_dir(&d_lrep).unwrap();
        let codex_l = proj.join(".codex/skills/s-link-repair");
        symlink(relative_symlink_target(&codex_l, &d_lrep), &codex_l).unwrap();
        ledger.deployed.insert(
            "s-link-repair".into(),
            DeployedSkill {
                content_hash: h_lrep,
                deployed_at: "2026-12-02T01:00:00Z".into(),
                links: active_links("s-link-repair"),
            },
        );

        // 6. ConflictUnmanaged: not in ledger, differing content
        let d_conf = proj.join(".agents/skills/s-conflict");
        fs::create_dir_all(&d_conf).unwrap();
        fs::write(d_conf.join("SKILL.md"), "# Different local\n").unwrap();

        // 7. EnabledOutdated: live == deployed != central
        let d_out = proj.join(".agents/skills/s-outdated");
        fs::create_dir_all(&d_out).unwrap();
        fs::write(d_out.join("SKILL.md"), "# Outdated v1\n").unwrap();
        let h_out_v1 = hash_skill_dir(&d_out).unwrap();
        create_links("s-outdated");
        ledger.deployed.insert(
            "s-outdated".into(),
            DeployedSkill {
                content_hash: h_out_v1,
                deployed_at: "2026-12-02T01:00:00Z".into(),
                links: active_links("s-outdated"),
            },
        );

        // 8. EnabledModified: live != central && live != deployed
        let d_mod = proj.join(".agents/skills/s-modified");
        fs::create_dir_all(&d_mod).unwrap();
        fs::write(d_mod.join("SKILL.md"), "# Edited locally\n").unwrap();
        create_links("s-modified");
        ledger.deployed.insert(
            "s-modified".into(),
            DeployedSkill {
                content_hash: "sha256:orig".into(),
                deployed_at: "2026-12-02T01:00:00Z".into(),
                links: active_links("s-modified"),
            },
        );

        // 9. Stale on_disk=true & Stale on_disk=false
        let d_stale = proj.join(".agents/skills/s-stale-disk");
        fs::create_dir_all(&d_stale).unwrap();
        fs::write(d_stale.join("SKILL.md"), "# Stale\n").unwrap();
        ledger.deployed.insert(
            "s-stale-disk".into(),
            DeployedSkill {
                content_hash: "sha256:s1".into(),
                deployed_at: "2026-12-02T01:00:00Z".into(),
                links: vec![],
            },
        );
        ledger.deployed.insert(
            "s-stale-orphan".into(),
            DeployedSkill {
                content_hash: "sha256:s2".into(),
                deployed_at: "2026-12-02T01:00:00Z".into(),
                links: vec![],
            },
        );

        // 10. Unmanaged user skill (.old-review-notes) vs excluded pending_cleanup staging dir
        let notes = proj.join(".agents/skills/.old-review-notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("SKILL.md"), "# User notes\n").unwrap();

        let pending = PendingCleanup {
            op: CleanupOp::Old,
            skill: "s-in-sync".into(),
            nonce: "0123456789abcdef".into(),
        };
        let staged_dir = pending.resolve_path(&proj, &[]).unwrap();
        fs::create_dir_all(&staged_dir).unwrap();
        fs::write(staged_dir.join("SKILL.md"), "# Interrupted staging\n").unwrap();
        ledger.pending_cleanup.push(pending);

        let state = evaluate_project(&proj, &catalog, &manifest, &ledger).unwrap();

        assert!(state.any_missing_preset);
        assert!(state.missing_presets.contains("GhostPreset"));
        assert!(state.resolved_presets.contains("Rust"));
        assert!(state.active_target_dirs.contains(".trae/skills"));

        let trae = state.agents.iter().find(|a| a.info.key == "trae").unwrap();
        assert!(trae.project_disabled);
        assert!(trae.dir_actively_linked);
        assert_eq!(trae.shared_active_peers, vec!["trae_cn"]);

        assert_eq!(
            state.skills["s-missing-from-lib"].status,
            SkillStatus::MissingFromLibrary
        );
        assert_eq!(state.skills["s-in-sync"].status, SkillStatus::EnabledInSync);
        assert!(state.skills["s-in-sync"].is_global);
        assert_eq!(
            state.skills["s-in-sync"].provenance,
            SkillProvenance::ViaPresets(vec!["Rust".into()])
        );
        assert!(matches!(
            state.skills["s-missing-dir"].status,
            SkillStatus::EnabledNeedRepair(ref r) if r.contains(&RepairReason::MissingCanonicalDir)
        ));
        assert!(matches!(
            state.skills["s-adopt"].status,
            SkillStatus::EnabledNeedRepair(ref r) if r.contains(&RepairReason::AdoptFreshClone)
        ));
        assert!(matches!(
            state.skills["s-ledger-repair"].status,
            SkillStatus::EnabledNeedRepair(ref r) if r.contains(&RepairReason::LedgerHashRepair)
        ));
        assert!(matches!(
            state.skills["s-link-repair"].status,
            SkillStatus::EnabledNeedRepair(ref r) if matches!(r.as_slice(), [RepairReason::LinksOutOfSync { .. }])
        ));
        assert_eq!(
            state.skills["s-conflict"].status,
            SkillStatus::ConflictUnmanaged
        );
        assert_eq!(
            state.skills["s-outdated"].status,
            SkillStatus::EnabledOutdated
        );
        assert_eq!(
            state.skills["s-modified"].status,
            SkillStatus::EnabledModified
        );
        assert_eq!(
            state.skills["s-stale-disk"].status,
            SkillStatus::Stale { on_disk: true }
        );
        assert_eq!(
            state.skills["s-stale-orphan"].status,
            SkillStatus::Stale { on_disk: false }
        );
        assert_eq!(
            state.skills["s-override"].status,
            SkillStatus::DisabledOverride
        );
        assert_eq!(
            state.skills[".old-review-notes"].status,
            SkillStatus::Unmanaged
        );
        assert!(!state.skills.contains_key(".old-s-in-sync-0123456789abcdef"));
        assert_eq!(state.skills["s-global"].status, SkillStatus::GlobalOnly);
        assert_eq!(state.skills["s-library"].status, SkillStatus::LibraryOnly);
    }
}
