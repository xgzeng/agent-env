//! Pure project state evaluation against Catalog, Manifest, StateLedger, and disk.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::agent::{self, SkillInstallDir};
use crate::config::Manifest;
use crate::fs_ops::is_managed_symlink;
use crate::git::{GitAwareness, inspect_git_awareness};
use crate::hash::{find_embedded_git, hash_skill_dir};
use crate::ledger::StateLedger;
use crate::skills_manager::{Catalog, SkillInfo};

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

/// Evaluated state for an installed built-in agent in the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentState {
    pub key: String,
    pub display_name: String,
    pub skill_install_dir: SkillInstallDir,
    pub has_mcp: bool,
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
) -> Result<ProjectState> {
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
impl EvaluatedSkill {
    /// Returns whether managed symlinks for this enabled skill are out of sync with disk or ledger.
    #[must_use]
    pub fn links_need_sync(&self) -> bool {
        !self.missing_links.is_empty()
            || !self.foreign_links.is_empty()
            || !self.obsolete_links.is_empty()
            || self.recorded_links != self.desired_links
    }
}

/// Evaluates the full current project state purely read-only, recognizing MCP presets from `known_mcp_presets`.
pub fn evaluate_project_with_known_mcp_presets(
    project_root: &Path,
    catalog: &Catalog,
    manifest: &Manifest,
    ledger: &StateLedger,
    known_mcp_presets: &BTreeSet<String>,
) -> Result<ProjectState> {
    let preset_members = build_preset_members(catalog);
    let (resolved_presets, missing_presets) =
        classify_manifest_presets(catalog, manifest, known_mcp_presets);
    let any_missing_preset = !missing_presets.is_empty();
    let (covering_presets, effective_enabled) =
        compute_effective_skills(manifest, &resolved_presets, &preset_members);
    let (agents, active_target_dirs) = evaluate_agents(catalog, manifest);

    let local_skills_dir = project_root.join(".agents").join("skills");
    let (skill_names, local_unmanaged_candidates) = collect_skill_universe(
        project_root,
        &local_skills_dir,
        catalog,
        manifest,
        ledger,
        &effective_enabled,
    );

    let ctx = SkillEvalContext {
        project_root,
        local_skills_dir: &local_skills_dir,
        catalog,
        manifest,
        ledger,
        effective_enabled: &effective_enabled,
        covering_presets: &covering_presets,
        active_target_dirs: &active_target_dirs,
        local_unmanaged_candidates: &local_unmanaged_candidates,
        any_missing_preset,
    };
    let mut skills = BTreeMap::new();
    for name in skill_names {
        let evaluated = evaluate_skill(&ctx, name)?;
        skills.insert(evaluated.name.clone(), evaluated);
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

fn build_preset_members(catalog: &Catalog) -> BTreeMap<String, BTreeSet<String>> {
    let mut preset_members: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut id_to_name: BTreeMap<&str, &str> = BTreeMap::new();
    for preset in &catalog.presets {
        preset_members.entry(preset.name.clone()).or_default();
        id_to_name.insert(preset.id.as_str(), preset.name.as_str());
    }
    for skill in &catalog.skills {
        for preset_name in &skill.presets {
            preset_members
                .entry(preset_name.clone())
                .or_default()
                .insert(skill.name.clone());
        }
        for preset_id in &skill.preset_ids {
            if let Some(&preset_name) = id_to_name.get(preset_id.as_str()) {
                preset_members
                    .entry(preset_name.to_owned())
                    .or_default()
                    .insert(skill.name.clone());
            }
        }
    }
    preset_members
}

fn classify_manifest_presets(
    catalog: &Catalog,
    manifest: &Manifest,
    known_mcp_presets: &BTreeSet<String>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut resolved = BTreeSet::new();
    let mut missing = BTreeSet::new();
    for p in manifest.presets.enabled_keys() {
        if catalog.find_preset(p).is_some() {
            resolved.insert(p.to_owned());
        } else if !known_mcp_presets.contains(p) {
            missing.insert(p.to_owned());
        }
    }
    (resolved, missing)
}

fn compute_effective_skills(
    manifest: &Manifest,
    resolved_presets: &BTreeSet<String>,
    preset_members: &BTreeMap<String, BTreeSet<String>>,
) -> (BTreeMap<String, Vec<String>>, BTreeSet<String>) {
    let mut covering_presets: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut effective_enabled = BTreeSet::new();
    for preset_name in resolved_presets {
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
    (covering_presets, effective_enabled)
}

fn evaluate_agents(catalog: &Catalog, manifest: &Manifest) -> (Vec<AgentState>, BTreeSet<String>) {
    let disabled_agents: BTreeSet<&str> = manifest.agents.disabled_keys().collect();
    let mut eligible_agents: Vec<(&'static dyn agent::AgentAdapter, String)> = Vec::new();
    let mut active_by_dir: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut active_target_dirs = BTreeSet::new();

    for adapter in agent::BUILTIN {
        if !catalog.installed_agents.contains(adapter.key()) {
            continue;
        }
        let skill_dir = adapter.skill_install_dir();
        match skill_dir {
            SkillInstallDir::SymlinkDir(dir) => {
                let norm_dir = dir.trim_matches('/').to_owned();
                if !disabled_agents.contains(adapter.key()) {
                    active_target_dirs.insert(norm_dir.clone());
                    active_by_dir
                        .entry(norm_dir.clone())
                        .or_default()
                        .push(adapter.key().to_owned());
                }
                eligible_agents.push((*adapter, norm_dir));
            }
            SkillInstallDir::Canonical | SkillInstallDir::None if adapter.supports_mcp() => {
                eligible_agents.push((*adapter, skill_dir.as_display_dir().to_owned()));
            }
            SkillInstallDir::Canonical | SkillInstallDir::None => {}
        }
    }

    let agents = eligible_agents
        .into_iter()
        .map(|(adapter, target_dir)| {
            let key = adapter.key();
            let peers = active_by_dir
                .get(&target_dir)
                .map(|keys| keys.iter().filter(|k| k.as_str() != key).cloned().collect())
                .unwrap_or_default();
            AgentState {
                key: key.to_owned(),
                display_name: adapter.display_name().to_owned(),
                skill_install_dir: adapter.skill_install_dir(),
                has_mcp: adapter.supports_mcp(),
                dir_actively_linked: active_target_dirs.contains(&target_dir),
                target_dir,
                project_disabled: disabled_agents.contains(key),
                shared_active_peers: peers,
            }
        })
        .collect();
    (agents, active_target_dirs)
}

fn collect_skill_universe(
    project_root: &Path,
    local_skills_dir: &Path,
    catalog: &Catalog,
    manifest: &Manifest,
    ledger: &StateLedger,
    effective_enabled: &BTreeSet<String>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut skill_names: BTreeSet<String> = catalog
        .skills
        .iter()
        .map(|s| s.name.clone())
        .chain(effective_enabled.iter().cloned())
        .chain(manifest.skills.disabled_keys().map(str::to_owned))
        .chain(ledger.deployed.keys().cloned())
        .collect();

    let pending_cleanup_paths: BTreeSet<PathBuf> = ledger
        .pending_cleanup
        .iter()
        .filter_map(|rec| rec.resolve_path(project_root, &[]).ok())
        .collect();

    let mut local_unmanaged_candidates = BTreeSet::new();
    if let Ok(read_dir) = fs::read_dir(local_skills_dir) {
        for entry in read_dir.flatten() {
            let path = entry.path();
            if pending_cleanup_paths.contains(&path) {
                continue;
            }
            if let Some(name) = entry.file_name().to_str()
                && fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir())
                && path.join("SKILL.md").is_file()
            {
                local_unmanaged_candidates.insert(name.to_owned());
                skill_names.insert(name.to_owned());
            }
        }
    }
    (skill_names, local_unmanaged_candidates)
}

struct SkillEvalContext<'a> {
    project_root: &'a Path,
    local_skills_dir: &'a Path,
    catalog: &'a Catalog,
    manifest: &'a Manifest,
    ledger: &'a StateLedger,
    effective_enabled: &'a BTreeSet<String>,
    covering_presets: &'a BTreeMap<String, Vec<String>>,
    active_target_dirs: &'a BTreeSet<String>,
    local_unmanaged_candidates: &'a BTreeSet<String>,
    any_missing_preset: bool,
}

fn evaluate_skill(ctx: &SkillEvalContext<'_>, name: String) -> Result<EvaluatedSkill> {
    let in_eff = ctx.effective_enabled.contains(&name);
    let catalog_entry = ctx.catalog.find_skill(&name).cloned();
    let in_lib = catalog_entry.is_some();
    let deployed_entry = ctx.ledger.deployed.get(&name);
    let in_ledger = deployed_entry.is_some();
    let deployed_hash = deployed_entry.map(|d| d.content_hash.clone());
    let recorded_links: BTreeSet<String> = deployed_entry
        .map(|d| d.links.iter().cloned().collect())
        .unwrap_or_default();

    let canonical_dir = ctx.local_skills_dir.join(&name);
    let meta = fs::symlink_metadata(&canonical_dir).ok();
    let on_disk = meta.is_some();
    let on_disk_is_real_dir = meta.as_ref().is_some_and(fs::Metadata::is_dir);

    let (live_hash, embedded_git) = if on_disk_is_real_dir {
        (
            Some(hash_skill_dir(&canonical_dir)?),
            find_embedded_git(&canonical_dir)?,
        )
    } else {
        (None, None)
    };

    // Compute central_hash lazily only when needed for comparison or ledger tracking.
    let central_hash = if let Some(lib) = &catalog_entry
        && on_disk
        && (in_eff || in_ledger)
        && fs::symlink_metadata(&lib.path).is_ok_and(|m| m.is_dir())
    {
        Some(hash_skill_dir(&lib.path)?)
    } else {
        None
    };

    let desired_links: BTreeSet<String> = if in_eff {
        ctx.active_target_dirs
            .iter()
            .map(|dir| format!("{dir}/{name}"))
            .collect()
    } else {
        BTreeSet::new()
    };

    let (missing_links, foreign_links, obsolete_links) = if in_eff {
        inspect_skill_links(ctx.project_root, &name, &desired_links, &recorded_links)?
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };

    let links_ok = in_eff
        && missing_links.is_empty()
        && foreign_links.is_empty()
        && obsolete_links.is_empty()
        && recorded_links == desired_links;
    let covered = ctx.covering_presets.contains_key(&name);
    let is_disabled_override =
        !in_eff && ctx.manifest.skills.is_disabled(&name) && (covered || ctx.any_missing_preset);
    let is_global = catalog_entry
        .as_ref()
        .is_some_and(|s| !s.deployed_to.is_empty());

    let status = classify_skill_status(SkillClassificationInput {
        in_eff,
        in_lib,
        on_disk,
        in_ledger,
        is_disabled_override,
        is_unmanaged_candidate: ctx.local_unmanaged_candidates.contains(&name),
        is_global,
        links_ok,
        live_hash: live_hash.as_deref(),
        central_hash: central_hash.as_deref(),
        deployed_hash: deployed_hash.as_deref(),
        missing_links: &missing_links,
        foreign_links: &foreign_links,
        obsolete_links: &obsolete_links,
    });

    let provenance = if in_eff {
        ctx.covering_presets
            .get(&name)
            .map_or(SkillProvenance::Explicit, |presets| {
                SkillProvenance::ViaPresets(presets.clone())
            })
    } else if matches!(status, SkillStatus::DisabledOverride) {
        SkillProvenance::OverrideOff
    } else {
        SkillProvenance::None
    };

    Ok(EvaluatedSkill {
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
    })
}

fn inspect_skill_links(
    project_root: &Path,
    skill_name: &str,
    desired_links: &BTreeSet<String>,
    recorded_links: &BTreeSet<String>,
) -> Result<(Vec<String>, Vec<String>, Vec<String>)> {
    let mut missing = Vec::new();
    let mut foreign = Vec::new();
    for rel in desired_links {
        let abs = project_root.join(rel);
        match fs::symlink_metadata(&abs) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => missing.push(rel.clone()),
            Err(e) => {
                return Err(e).with_context(|| format!("inspecting symlink '{}'", abs.display()));
            }
            Ok(_) if !is_managed_symlink(&abs, project_root, skill_name)? => {
                foreign.push(rel.clone());
            }
            Ok(_) => {}
        }
    }
    let obsolete = recorded_links
        .iter()
        .filter(|rec| !desired_links.contains(*rec))
        .cloned()
        .collect();
    Ok((missing, foreign, obsolete))
}

struct SkillClassificationInput<'a> {
    in_eff: bool,
    in_lib: bool,
    on_disk: bool,
    in_ledger: bool,
    is_disabled_override: bool,
    is_unmanaged_candidate: bool,
    is_global: bool,
    links_ok: bool,
    live_hash: Option<&'a str>,
    central_hash: Option<&'a str>,
    deployed_hash: Option<&'a str>,
    missing_links: &'a [String],
    foreign_links: &'a [String],
    obsolete_links: &'a [String],
}

fn classify_skill_status(input: SkillClassificationInput<'_>) -> SkillStatus {
    let links_reason = || RepairReason::LinksOutOfSync {
        missing_links: input.missing_links.to_vec(),
        foreign_links: input.foreign_links.to_vec(),
        obsolete_links: input.obsolete_links.to_vec(),
    };

    if input.in_eff {
        if !input.in_lib {
            return SkillStatus::MissingFromLibrary;
        }
        if !input.on_disk {
            let mut reasons = vec![RepairReason::MissingCanonicalDir];
            if !input.foreign_links.is_empty() || !input.obsolete_links.is_empty() {
                reasons.push(links_reason());
            }
            return SkillStatus::EnabledNeedRepair(reasons);
        }
        let matches_central = input.live_hash.is_some() && input.live_hash == input.central_hash;
        if !input.in_ledger {
            if matches_central {
                let mut reasons = vec![RepairReason::AdoptFreshClone];
                if !input.links_ok {
                    reasons.push(links_reason());
                }
                return SkillStatus::EnabledNeedRepair(reasons);
            }
            return SkillStatus::ConflictUnmanaged;
        }
        let deployed_matches_central =
            input.deployed_hash.is_some() && input.deployed_hash == input.central_hash;
        return match (matches_central, deployed_matches_central, input.links_ok) {
            (true, true, true) => SkillStatus::EnabledInSync,
            (true, true, false) => SkillStatus::EnabledNeedRepair(vec![links_reason()]),
            (true, false, links_ok) => {
                let mut reasons = vec![RepairReason::LedgerHashRepair];
                if !links_ok {
                    reasons.push(links_reason());
                }
                SkillStatus::EnabledNeedRepair(reasons)
            }
            (false, _, _)
                if input.live_hash.is_some() && input.live_hash == input.deployed_hash =>
            {
                SkillStatus::EnabledOutdated
            }
            (false, _, _) => SkillStatus::EnabledModified,
        };
    }

    if input.in_ledger {
        SkillStatus::Stale {
            on_disk: input.on_disk,
        }
    } else if input.is_disabled_override {
        SkillStatus::DisabledOverride
    } else if input.on_disk && input.is_unmanaged_candidate {
        SkillStatus::Unmanaged
    } else if !input.on_disk && input.is_global {
        SkillStatus::GlobalOnly
    } else {
        SkillStatus::LibraryOnly
    }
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
    use crate::skills_manager::{Catalog, PresetInfo, SkillInfo};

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
        fs::create_dir_all(proj.join(".claude/skills")).unwrap();

        let catalog = Catalog {
            installed_agents: ["antigravity".into(), "codex".into(), "claude_code".into()].into(),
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
        manifest.agents.disable("antigravity");

        let mut ledger = StateLedger::default();
        let active_links = |name: &str| {
            vec![
                format!(".codex/skills/{name}"),
                format!(".claude/skills/{name}"),
            ]
        };
        let create_links = |name: &str| {
            for dir in [".codex/skills", ".claude/skills"] {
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
        assert!(state.active_target_dirs.contains(".claude/skills"));

        let antigravity = state
            .agents
            .iter()
            .find(|a| a.key == "antigravity")
            .unwrap();
        assert!(antigravity.project_disabled);
        assert!(!antigravity.dir_actively_linked);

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
