//! Project snapshots and mutations through the shared Rust planner.

use std::sync::Arc;

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use crate::ResourceKind;
use crate::blocker::ConfirmableBlocker;
use crate::project::exec::{FaultHook, commit_mutation_with_hook};
use crate::project::items::{self, ProjectItems, Snapshot};
use crate::project::plan::ProjectSnapshot;
use crate::project::{CommitOutcome, Edit, PlannedMutation, Request};

use crate::registry;
use crate::registry::{Registry, load_skills};

#[derive(Debug)]
pub enum ApplyOutcome {
    Applied,
    Confirm(Confirmation),
}

#[derive(Debug)]
pub struct Confirmation {
    plan: Box<PlannedMutation>,
    pub blockers: Vec<ConfirmableBlocker>,
}

impl Confirmation {
    pub fn creates_manifest(&self) -> bool {
        self.plan.creates_manifest()
    }
}

/// Diagnostics and native deployment differences observed when opening or refreshing.
pub struct ProjectStatus {
    pub warnings: Vec<String>,
    pub hard_blockers: Vec<crate::blocker::HardBlocker>,
    pub mcp: Option<crate::project::mcp::plan::Plan>,
}

/// A loaded project. Each action is planned against the last successful refresh.
pub struct Project {
    root: PathBuf,
    status: ProjectStatus,
    registry: Arc<Registry>,
    snapshot: ProjectSnapshot,
    reload_required: bool,
    reload_skills: bool,
    registry_path: Option<PathBuf>,
    protected: Vec<PathBuf>,
}

impl Project {
    pub fn open(path: &Path) -> Result<Self, String> {
        let skills = load_skills(None).map_err(|e| e.to_string())?;
        let mut project = Self::with_registry(
            path,
            skills,
            registry::default_dir().map_err(|e| e.to_string())?,
        )?;
        project.reload_skills = true;
        Ok(project)
    }

    /// Use supplied skills and host agents, reading servers and presets from the specified directory.
    pub fn with_registry(
        path: &Path,
        registry: Registry,
        registry_path: PathBuf,
    ) -> Result<Self, String> {
        let protected = registry.default_protected_paths();
        Self::with_inputs(path, registry, Some(registry_path), protected).map_err(|e| e.to_string())
    }

    /// Load a project with explicit inputs, including isolated or skill-only environments.
    pub fn with_inputs(
        path: &Path,
        registry: Registry,
        registry_path: Option<PathBuf>,
        protected: Vec<PathBuf>,
    ) -> anyhow::Result<Self> {
        let (registry, source) = match registry_path {
            Some(dir) => {
                let (registry, load) = registry.load_definitions(&dir);
                (registry, Some((dir, load)))
            }
            None => (Arc::new(registry), None),
        };
        Self::from_inputs(path, registry, source, protected)
    }

    /// Open another project using an already loaded registry revision.
    /// Commits revalidate the source files in `registry_path` under the project lock.
    pub fn with_shared_registry(
        path: &Path,
        registry: Arc<Registry>,
        registry_path: PathBuf,
    ) -> anyhow::Result<Self> {
        let protected = registry.default_protected_paths();
        let load = registry::RegistryLoad::Loaded(Arc::clone(&registry));
        Self::from_inputs(path, registry, Some((registry_path, load)), protected)
    }

    fn from_inputs(
        path: &Path,
        registry: Arc<Registry>,
        source: Option<(PathBuf, registry::RegistryLoad)>,
        protected: Vec<PathBuf>,
    ) -> anyhow::Result<Self> {
        let root = path.canonicalize()?;
        let (registry_path, load) = source.unzip();
        let snapshot = ProjectSnapshot::from_inputs(
            &root,
            &registry,
            registry_path.as_deref().zip(load),
            &protected,
        )?;
        let plan = snapshot.status(&registry, &protected)?;
        let status = ProjectStatus {
            warnings: plan.warnings,
            hard_blockers: plan.hard_blockers,
            mcp: plan.mcp,
        };
        Ok(Self {
            root,
            registry,
            protected,
            registry_path,
            snapshot,
            reload_required: false,
            reload_skills: false,
            status,
        })
    }

    /// Complete an interactive open before displaying the project. Approval covers
    /// only creation at the path shown, even if replay discovers other changes.
    pub fn finish_open(&mut self, approved_manifest: Option<PathBuf>) -> Result<(), String> {
        if self.snapshot.manifest_exists {
            return Ok(());
        }
        let path = approved_manifest
            .ok_or("The manifest disappeared. Reopen the project to initialize it.")?;
        let approved = HashSet::from([ConfirmableBlocker::CreateManifest { path }]);
        let plan = self.plan(&Request::init()).map_err(|e| e.to_string())?;
        match self.commit(&plan, Some(&approved), &mut FaultHook::None, Self::refresh)? {
            ApplyOutcome::Applied if self.snapshot.manifest_exists => Ok(()),
            ApplyOutcome::Applied => {
                Err("The project manifest disappeared during initialization.".into())
            }
            ApplyOutcome::Confirm(review) => Err(format!(
                "Initialization requires further review. Run agent-env init in this folder.\n{}",
                review
                    .blockers
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            )),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn registry(&self) -> &Registry {
        &self.registry
    }
    pub fn registry_path(&self) -> Option<&Path> {
        self.registry_path.as_deref()
    }
    pub fn protected_paths(&self) -> &[PathBuf] {
        &self.protected
    }
    pub fn status(&self) -> &ProjectStatus {
        &self.status
    }
    pub fn manifest(&self) -> &super::Manifest {
        &self.snapshot.manifest
    }
    pub fn state(&self) -> &super::ProjectState {
        &self.snapshot.state
    }
    pub fn reload_required(&self) -> bool {
        self.reload_required
    }

    pub fn plan(&self, request: &Request) -> anyhow::Result<PlannedMutation> {
        anyhow::ensure!(
            !self.reload_required,
            "Reload the project before trying again."
        );
        self.snapshot.plan(&self.registry, request, &self.protected)
    }

    pub fn execute(
        &mut self,
        plan: &PlannedMutation,
        approved: Option<&HashSet<ConfirmableBlocker>>,
        force: bool,
        hook: &mut FaultHook,
    ) -> anyhow::Result<CommitOutcome> {
        anyhow::ensure!(
            !self.reload_required,
            "Reload the project before trying again."
        );
        let result = commit_mutation_with_hook(
            &self.root,
            &self.registry,
            plan,
            approved,
            force,
            &self.protected,
            hook,
        );
        self.reload_required = match &result {
            Ok(CommitOutcome::HardBlocked(_)) => false,
            Ok(CommitOutcome::NeedsConfirmation { blockers, .. }) => blockers.is_empty(),
            _ => true,
        };
        result
    }

    pub fn refresh(&mut self) -> Result<(), String> {
        if self.reload_skills {
            self.refresh_with_registry(load_skills(None).map_err(|e| e.to_string())?)
        } else {
            self.refresh_local().map_err(|e| e.to_string())
        }
    }

    pub fn refresh_with_registry(&mut self, registry: Registry) -> Result<(), String> {
        let protected = registry.default_protected_paths();
        self.reload(registry, protected).map_err(|e| e.to_string())
    }

    fn reload(&mut self, registry: Registry, protected: Vec<PathBuf>) -> anyhow::Result<()> {
        let mut fresh =
            Self::with_inputs(&self.root, registry, self.registry_path.clone(), protected)?;
        fresh.reload_skills = self.reload_skills;
        *self = fresh;
        Ok(())
    }

    pub fn item_request(&self, kind: ResourceKind, id: String, enabled: bool) -> Request {
        Request::set(kind, id, enabled)
    }

    pub fn repair_item_request(&self, kind: ResourceKind, id: String) -> Request {
        Request::repair(kind, id)
    }

    pub fn owned_mcp_keys(&self) -> BTreeSet<String> {
        self.snapshot.owned_mcp_keys()
    }

    pub fn registry_load(&self) -> Option<&registry::RegistryLoad> {
        self.snapshot.registry()
    }

    pub fn refresh_local(&mut self) -> anyhow::Result<()> {
        let skills = Registry {
            installed_agents: self.registry.installed_agents.clone(),
            skills: self.registry.skills.clone(),
            ..Registry::default()
        };
        self.reload(skills, self.protected.clone())
    }

    pub fn definitions(&self) -> Option<&registry::Registry> {
        self.snapshot
            .registry()
            .and_then(registry::RegistryLoad::registry)
    }

    /// Returns all defined registry MCP servers currently enabled in this project.
    pub fn enabled_mcp_servers(&self) -> Vec<(&str, &crate::mcp::McpServer)> {
        let Some(registry) = self.definitions() else {
            return Vec::new();
        };
        let selection = self.manifest().mcp_selection(registry);
        selection
            .enabled_servers
            .into_iter()
            .filter_map(|id| {
                registry
                    .mcp_servers
                    .get_key_value(&id)
                    .map(|(k, v)| (k.as_str(), v))
            })
            .collect()
    }

    pub fn missing_enabled(&self, kind: ResourceKind) -> BTreeSet<String> {
        self.definitions()
            .map_or_else(Default::default, |registry| {
                self.manifest().missing_enabled(registry, kind)
            })
    }

    pub fn disable_missing(&self, kind: ResourceKind, ids: BTreeSet<String>) -> Option<Request> {
        self.registry_path.as_ref()?;
        (!ids.is_empty()).then(|| {
            Request::from_edits(
                ids.into_iter()
                    .map(|name| Edit::Set {
                        kind,
                        name,
                        enabled: false,
                    })
                    .collect(),
            )
        })
    }

    pub fn registry_issue(&self) -> Option<&str> {
        match self.snapshot.registry()? {
            registry::RegistryLoad::Failed(error) => Some(error),
            registry::RegistryLoad::Absent => self.mcp_plan()?.blockers.first().map(String::as_str),
            registry::RegistryLoad::Loaded(_) => None,
        }
    }

    pub fn mcp_label<'a>(&'a self, kind: ResourceKind, id: &'a str) -> &'a str {
        let registry = self.definitions();
        match kind {
            ResourceKind::Preset => registry.and_then(|r| r.find_preset(id)).map_or(
                if registry::Registry::is_uuid_like(id) {
                    "Missing preset"
                } else {
                    id
                },
                |(_, p)| p.name.trim(),
            ),
            ResourceKind::McpServer => registry.and_then(|r| r.mcp_servers.get(id)).map_or(
                if registry::Registry::is_uuid_like(id) {
                    "Missing server"
                } else {
                    id
                },
                |s| s.name.as_str(),
            ),
            ResourceKind::Skill => "",
        }
    }

    pub fn display_message(&self, message: &str) -> String {
        match self.definitions() {
            Some(reg) => reg.replace_uuid_labels(message),
            None => registry::Registry::default().replace_uuid_labels(message),
        }
    }

    pub fn mcp_plan(&self) -> Option<&crate::project::mcp::plan::Plan> {
        self.status.mcp.as_ref()
    }

    /// Returns a human-readable explanation of why an item needs repair or attention.
    pub fn repair_detail(
        &self,
        kind: ResourceKind,
        id: &str,
        rows: &ProjectItems,
    ) -> Option<String> {
        use crate::project::mcp::plan::{ActionKind, DeploymentStatus};
        use crate::project::{RepairReason, SkillStatus};

        let row = rows.get(&kind)?.get(id)?;
        if row.registry_unavailable {
            return Some("MCP registry is unavailable.".into());
        }
        if !row.defined {
            return Some(format!("{} is missing from the library.", kind.label()));
        }

        match kind {
            ResourceKind::Skill => {
                let skill = self.snapshot.state.skills.get(id)?;
                let mut detail = match &skill.status {
                    SkillStatus::EnabledNeedRepair(reasons) => {
                        let mut parts = Vec::new();
                        for reason in reasons {
                            match reason {
                                RepairReason::MissingCanonicalDir => {
                                    parts.push(format!("Missing .agents/skills/{id}"));
                                }
                                RepairReason::AdoptFreshClone => {
                                    parts.push("Local copy matches library; ready to adopt".into());
                                }
                                RepairReason::LedgerHashRepair => {
                                    parts.push("State ledger hash is out of date".into());
                                }
                                RepairReason::LinksOutOfSync {
                                    missing_links,
                                    foreign_links,
                                    obsolete_links,
                                } => {
                                    if !missing_links.is_empty() {
                                        parts.push(format!(
                                            "Missing link: {}",
                                            missing_links.join(", ")
                                        ));
                                    }
                                    if !foreign_links.is_empty() {
                                        parts.push(format!(
                                            "Foreign link conflict: {}",
                                            foreign_links.join(", ")
                                        ));
                                    }
                                    if !obsolete_links.is_empty() {
                                        parts.push(format!(
                                            "Obsolete link: {}",
                                            obsolete_links.join(", ")
                                        ));
                                    }
                                }
                            }
                        }
                        if parts.is_empty() {
                            "Deployment needs repair".into()
                        } else {
                            parts.join("; ")
                        }
                    }
                    SkillStatus::EnabledOutdated => {
                        let has_links = !skill.missing_links.is_empty()
                            || !skill.foreign_links.is_empty()
                            || !skill.obsolete_links.is_empty();
                        if has_links {
                            "Central library has a newer version and agent links need repair".into()
                        } else {
                            "Central library has a newer version".into()
                        }
                    }
                    SkillStatus::EnabledModified => {
                        format!("Locally edited in .agents/skills/{id}")
                    }
                    SkillStatus::ConflictUnmanaged => {
                        format!("Differing unmanaged copy exists at .agents/skills/{id}")
                    }
                    SkillStatus::Stale { on_disk: true } => {
                        "No longer enabled; deployed copy remains on disk".into()
                    }
                    SkillStatus::Stale { on_disk: false } => {
                        "No longer enabled; orphaned ledger or links remain".into()
                    }
                    SkillStatus::MissingFromLibrary => {
                        "Requested skill is missing from Skills Manager".into()
                    }
                    _ => return None,
                };
                if skill.embedded_git.is_some() {
                    detail.push_str("; embedded .git detected");
                }
                Some(detail)
            }
            ResourceKind::McpServer => {
                let entry_key = self.definitions().map_or(id, |r| r.server_key(id));
                let mut parts = Vec::new();
                if let Some(plan) = self.mcp_plan() {
                    for file in &plan.files {
                        let agent = crate::agent::display_name(file.agent);
                        for action in file.actions.iter().filter(|a| a.server == entry_key) {
                            let verb = match action.kind {
                                ActionKind::Create => "Create native entry",
                                ActionKind::Adopt => "Adopt matching native entry",
                                ActionKind::Update => "Update native entry",
                                ActionKind::Remove => "Remove stale native entry",
                                ActionKind::Forget => "Clear missing ownership",
                                ActionKind::Recover => "Recover interrupted write",
                            };
                            if action.confirm {
                                parts.push(format!("{agent}: {verb} (confirmation required)"));
                            } else {
                                parts.push(format!("{agent}: {verb}"));
                            }
                        }
                        if let Some(status) = file.statuses.get(entry_key)
                            && *status != DeploymentStatus::InSync
                        {
                            parts.push(format!("{agent}: {}", status.label()));
                        }
                    }
                }
                if parts.is_empty() {
                    for (agent_key, status) in &row.targets {
                        if *status != crate::project::items::TargetStatus::Deployed {
                            let agent = crate::agent::display_name(agent_key);
                            parts.push(format!("{agent}: {}", status.label()));
                        }
                    }
                }
                if parts.is_empty() && row.selection.enabled && row.targets.is_empty() {
                    return Some("No eligible active target agent in this project".into());
                }
                (!parts.is_empty()).then(|| parts.join("; "))
            }
            ResourceKind::Preset => {
                let preset = row.preset.as_ref()?;
                if preset.changed() {
                    return Some(
                        "Update saved membership to include new members and drop removed ones."
                            .into(),
                    );
                }
                let mut members = Vec::new();
                for skill_id in &preset.skills {
                    if let Some(member) = rows
                        .get(&ResourceKind::Skill)
                        .and_then(|map| map.get(skill_id))
                        && member.repair
                    {
                        members.push(member.label.clone());
                    }
                }
                for mcp_id in &preset.mcps {
                    if let Some(member) = rows
                        .get(&ResourceKind::McpServer)
                        .and_then(|map| map.get(mcp_id))
                        && member.repair
                    {
                        members.push(member.label.clone());
                    }
                }
                if members.is_empty() {
                    return None;
                }
                let shown = members.len().min(3);
                let mut summary =
                    format!("Members needing repair: {}", members[..shown].join(", "));
                if members.len() > shown {
                    summary.push_str(&format!(", and {} more", members.len() - shown));
                }
                Some(summary)
            }
        }
    }

    pub fn items(&self) -> ProjectItems {
        items::items(
            self.snapshot.registry(),
            Snapshot {
                manifest: self.manifest(),
                state: self.state(),
            },
            self.mcp_plan(),
        )
    }

    pub fn apply(&mut self, request: Request) -> Result<ApplyOutcome, String> {
        self.apply_with_hook(request, &mut FaultHook::None, Self::refresh)
    }

    #[doc(hidden)]
    pub fn apply_with_hook(
        &mut self,
        request: Request,
        hook: &mut FaultHook,
        reload: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<ApplyOutcome, String> {
        let plan = self.plan(&request).map_err(|e| e.to_string())?;
        self.commit(&plan, None, hook, reload)
    }

    pub fn confirm(&mut self, confirmation: Confirmation) -> Result<ApplyOutcome, String> {
        let approved = confirmation.blockers.into_iter().collect();
        self.commit(
            &confirmation.plan,
            Some(&approved),
            &mut FaultHook::None,
            Self::refresh,
        )
    }

    fn commit(
        &mut self,
        plan: &PlannedMutation,
        approved: Option<&HashSet<ConfirmableBlocker>>,
        hook: &mut FaultHook,
        reload: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<ApplyOutcome, String> {
        let result = self.execute(plan, approved, false, hook);
        let message = match result {
            Ok(CommitOutcome::Applied(summary)) => {
                reload(self).map_err(|e| format!("Change applied. Reload failed: {e}"))?;
                // The refreshed status uses full focus, so keep warnings from the focused edit.
                for warning in summary.warnings {
                    if !self.status.warnings.contains(&warning) {
                        self.status.warnings.push(warning);
                    }
                }
                return Ok(ApplyOutcome::Applied);
            }
            Ok(CommitOutcome::HardBlocked(items)) => {
                let reason = items
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(reason);
            }
            Ok(CommitOutcome::NeedsConfirmation { plan, blockers, .. }) if !blockers.is_empty() => {
                return Ok(ApplyOutcome::Confirm(Confirmation { plan, blockers }));
            }
            Ok(CommitOutcome::NeedsConfirmation { .. }) => {
                "Project changed on disk. Check the refreshed state and retry the action.".into()
            }
            Ok(CommitOutcome::Partial {
                summary,
                pending,
                error,
            }) => {
                format!(
                    "Apply interrupted: {error}\nCompleted: {}\nPending: {}",
                    crate::project::format_summary(&summary, None),
                    pending.join(", ")
                )
            }
            Err(e) => format!("Apply failed: {e}"),
        };
        match reload(self) {
            Ok(()) => Err(message),
            Err(e) => Err(format!("{message}\nReload failed: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ResourceKind;
    use crate::project::Manifest;

    #[test]
    fn opening_requires_approval_for_the_selected_manifest_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let installed = BTreeSet::from(["codex".to_owned()]);
        let open = || {
            Project::with_inputs(
                &root,
                Registry {
                    installed_agents: installed.clone(),
                    ..Registry::default()
                },
                None,
                vec![],
            )
            .unwrap()
        };
        assert!(!Manifest::exists_in(&root).unwrap());
        let mut project = open();
        assert!(project.finish_open(None).is_err());
        assert!(project.finish_open(Some(root.join("other"))).is_err());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        project.finish_open(Some(Manifest::path_in(&root))).unwrap();
        assert_eq!(Manifest::load(&root).unwrap().agents, installed);
        assert!(Manifest::exists_in(&root).unwrap());
        open().finish_open(None).unwrap();
    }

    #[test]
    fn opening_preserves_a_manifest_created_while_the_prompt_was_open() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        assert!(!Manifest::exists_in(&root).unwrap());
        let path = Manifest::path_in(&root);
        let existing = "# created elsewhere\nversion = 1\ngitignore = false\n";
        std::fs::write(&path, existing).unwrap();
        let mut project = Project::with_inputs(&root, Registry::default(), None, vec![]).unwrap();
        project.finish_open(Some(path.clone())).unwrap();
        assert!(!project.manifest().gitignore);
        assert_eq!(std::fs::read_to_string(path).unwrap(), existing);
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn projects_share_definitions_but_resolve_selections_independently() {
        let dir = tempfile::tempdir().unwrap();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        std::fs::create_dir(registry::mcps_dir(dir.path())).unwrap();
        std::fs::write(
            registry::server_path(dir.path(), "search"),
            "version = 1\ntransport = 'stdio'\ncommand = 'search'\n",
        )
        .unwrap();
        let registry = Arc::new(registry::load(dir.path()).unwrap().unwrap());
        let mut manifest = Manifest::default();
        manifest.mcps.enable("search");
        manifest.save(first.path(), &[]).unwrap();

        let open = |path: &Path| {
            Project::with_shared_registry(path, Arc::clone(&registry), dir.path().to_owned())
                .unwrap()
        };
        let enabled = open(first.path());
        let available = open(second.path());
        assert!(std::ptr::eq(enabled.registry(), available.registry()));
        assert!(
            enabled.items()[&ResourceKind::McpServer]["search"]
                .selection
                .enabled
        );
        assert!(
            !available.items()[&ResourceKind::McpServer]["search"]
                .selection
                .enabled
        );
    }
}
