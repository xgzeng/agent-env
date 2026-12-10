//! Project snapshots and mutations through the shared Rust planner.

use agent_env::library::{self, Rows, Snapshot};
use std::path::{Path, PathBuf};

use agent_env::engine::plan::DraftSnapshot;
use agent_env::engine::{CommitOutcome, MutationIntent, PlannedMutation};
use agent_env::mcp::{commands, registry};
use agent_env::skills_manager::{Catalog, load_catalog};

use agent_env::blocker::ConfirmableBlocker;
use agent_env::engine::exec::{FaultHook, commit_mutation_with_hook};
use std::collections::HashSet;

#[derive(Debug)]
pub enum SaveOutcome {
    Saved,
    Confirm(Confirmation),
}

#[derive(Debug)]
pub struct Confirmation {
    plan: Box<PlannedMutation>,
    pub blockers: Vec<ConfirmableBlocker>,
}

pub struct Project {
    pub root: PathBuf,
    pub plan: PlannedMutation,
    pub catalog: Catalog,
    snapshot: DraftSnapshot,
    pub reload_required: bool,
    registry_path: PathBuf,
    protected: Vec<PathBuf>,
    saved_plan: PlannedMutation,
    edits: Vec<MutationIntent>,
}

impl Project {
    pub fn open(path: &Path) -> Result<Self, String> {
        let catalog = load_catalog(None).map_err(|e| e.to_string())?;
        Self::with_catalog(
            path,
            catalog,
            commands::registry_path().map_err(|e| e.to_string())?,
        )
    }

    fn with_catalog(path: &Path, catalog: Catalog, registry_path: PathBuf) -> Result<Self, String> {
        let root = path.canonicalize().map_err(|e| e.to_string())?;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let protected = catalog.protected_paths(home.as_deref());
        let snapshot = DraftSnapshot::load(&root, &catalog, Some(&registry_path), &protected)
            .map_err(|e| e.to_string())?;
        let plan = snapshot
            .draft(&catalog, &[], &protected)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            root,
            catalog,
            protected,
            registry_path,
            snapshot,
            reload_required: false,
            edits: Vec::new(),
            saved_plan: plan.clone(),
            plan,
        })
    }

    pub fn discard(&mut self) {
        self.edits.clear();
        self.plan.clone_from(&self.saved_plan);
    }

    pub fn item_intent(&self, kind: library::Kind, id: String, enabled: bool) -> MutationIntent {
        MutationIntent::library_item(kind, id, Some(enabled), Some(&self.registry_path))
    }

    pub fn preset_pair_intent(
        &self,
        skill_name: String,
        mcp_id: String,
        enabled: bool,
    ) -> MutationIntent {
        MutationIntent::ReconcilePresetPair {
            skill_name,
            mcp_id,
            enabled: Some(enabled),
            registry_path: self.registry_path.clone(),
        }
    }

    pub fn dirty(&self) -> bool {
        !self.edits.is_empty()
    }

    pub fn stage(&mut self, intent: MutationIntent) -> Result<(), String> {
        if self.reload_required {
            return Err("Reload the saved project before editing.".into());
        }
        let mut edits = self.edits.clone();
        edits.push(intent);
        let plan = self
            .snapshot
            .draft(&self.catalog, &edits, &self.protected)
            .map_err(|e| e.to_string())?;
        if !plan.retains_edits(&edits) {
            edits.clear();
        }
        self.edits = edits;
        self.plan = plan;
        Ok(())
    }

    #[cfg(test)]
    pub fn select_item(
        &mut self,
        kind: library::Kind,
        id: &str,
        enable: bool,
    ) -> Result<(), String> {
        use commands::SelectionChange::*;
        use library::Kind::*;
        let id = id.to_owned();
        let intent = match (kind, enable) {
            (Skill, true) => MutationIntent::EnableSkills(vec![id]),
            (Skill, false) => MutationIntent::DisableSkills(vec![id]),
            (SkillPreset, true) => MutationIntent::EnablePresets(vec![id]),
            (SkillPreset, false) => MutationIntent::DisablePresets(vec![id]),
            (McpServer, true) => self.mcp_edit(EnableServer(id)),
            (McpServer, false) => self.mcp_edit(DisableServer(id)),
            (McpPreset, true) => self.mcp_edit(EnablePreset(id)),
            (McpPreset, false) => self.mcp_edit(DisablePreset(id)),
        };
        self.stage(intent)
    }

    #[cfg(test)]
    pub fn mcp_edit(&self, change: commands::SelectionChange) -> MutationIntent {
        MutationIntent::McpSelection {
            change,
            registry_path: self.registry_path.clone(),
        }
    }

    pub fn registry(&self) -> Option<&registry::Registry> {
        self.snapshot
            .registry()
            .and_then(registry::RegistryLoad::registry)
    }

    pub fn refresh(&mut self) -> Result<(), String> {
        self.refresh_with_catalog(load_catalog(None).map_err(|e| e.to_string())?)
    }

    fn refresh_with_catalog(&mut self, catalog: Catalog) -> Result<(), String> {
        let mut fresh = Self::with_catalog(&self.root, catalog, self.registry_path.clone())?;
        if !self.edits.is_empty() {
            fresh.plan = fresh
                .snapshot
                .draft(&fresh.catalog, &self.edits, &fresh.protected)
                .map_err(|e| e.to_string())?;
            if fresh.plan.retains_edits(&self.edits) {
                fresh.edits.clone_from(&self.edits);
            }
        }
        *self = fresh;
        Ok(())
    }

    pub fn missing_enabled(&self, kind: library::Kind) -> std::collections::BTreeSet<String> {
        self.registry().map_or_else(Default::default, |registry| {
            registry.missing_enabled(&self.saved_plan.initial_manifest, &self.catalog, kind)
        })
    }

    pub fn disable_missing(
        &self,
        kind: library::Kind,
        ids: std::collections::BTreeSet<String>,
    ) -> MutationIntent {
        MutationIntent::DisableMissingMcp {
            kind,
            ids,
            registry_path: self.registry_path.clone(),
        }
    }

    pub fn registry_issue(&self) -> Option<&str> {
        match self.snapshot.registry()? {
            registry::RegistryLoad::Failed(error) => Some(error),
            registry::RegistryLoad::Absent => {
                self.saved_mcp()?.blockers.first().map(String::as_str)
            }
            registry::RegistryLoad::Loaded(_) => None,
        }
    }

    pub fn mcp_label(&self, kind: library::Kind, id: &str) -> &str {
        let registry = self.registry();
        match kind {
            library::Kind::McpPreset => registry
                .and_then(|r| r.presets.get(id))
                .map_or("Missing preset", |p| {
                    p.name.as_deref().unwrap_or("Unnamed preset")
                }),
            library::Kind::McpServer => registry
                .and_then(|r| r.servers.get(id))
                .map_or("Missing server", |s| {
                    s.name.as_deref().unwrap_or("Unnamed server")
                }),
            _ => "",
        }
    }

    pub fn display_message(&self, message: &str) -> String {
        let mut result = String::new();
        for token in
            message.split_inclusive(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        {
            let word = token
                .trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'));
            let uuid = word.len() == 36
                && word.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                });
            if uuid {
                let label = self
                    .registry()
                    .and_then(|r| {
                        r.servers
                            .get(word)
                            .and_then(|server| server.name.as_deref())
                            .or_else(|| {
                                r.presets
                                    .get(word)
                                    .and_then(|preset| preset.name.as_deref())
                            })
                    })
                    .unwrap_or("unavailable MCP item");
                result.push_str(label);
                result.push_str(&token[word.len()..]);
            } else {
                result.push_str(token);
            }
        }
        result
    }

    pub fn saved_mcp(&self) -> Option<&agent_env::mcp::plan::Plan> {
        self.saved_plan.mcp.as_ref()
    }

    pub fn library(&self) -> Rows {
        library::rows(
            &self.catalog,
            self.registry(),
            Snapshot {
                manifest: &self.saved_plan.initial_manifest,
                state: &self.saved_plan.initial_state,
            },
            Snapshot {
                manifest: &self.plan.target_manifest,
                state: &self.plan.target_state,
            },
            self.saved_plan.mcp.as_ref(),
            &self.edits,
        )
    }

    pub fn save(&mut self, confirmation: Option<Confirmation>) -> Result<SaveOutcome, String> {
        self.commit(confirmation, &mut FaultHook::None, Self::refresh)
    }

    #[cfg(test)]
    fn save_with_reload(
        &mut self,
        reload: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<SaveOutcome, String> {
        self.commit(None, &mut FaultHook::None, reload)
    }

    fn commit(
        &mut self,
        confirmation: Option<Confirmation>,
        hook: &mut FaultHook,
        reload: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<SaveOutcome, String> {
        if self.reload_required {
            return Err("Reload the project before trying again.".into());
        }
        if !self.dirty() {
            return Ok(SaveOutcome::Saved);
        }
        let plan = confirmation.as_ref().map_or(&self.plan, |c| &c.plan);
        let approved: Option<HashSet<_>> = confirmation
            .as_ref()
            .map(|c| c.blockers.iter().cloned().collect());
        let result = commit_mutation_with_hook(
            &self.root,
            &self.catalog,
            plan,
            approved.as_ref(),
            false,
            &self.protected,
            hook,
        );
        let message = match result {
            Ok(CommitOutcome::Applied(_)) => {
                self.edits.clear();
                self.reload_required = true;
                reload(self).map_err(|e| format!("Change applied. Reload failed: {e}"))?;
                return Ok(SaveOutcome::Saved);
            }
            Ok(CommitOutcome::HardBlocked(items)) => {
                let reason = items
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n");
                if !items.iter().any(agent_env::blocker::HardBlocker::is_stale) {
                    return Err(reason);
                }
                format!(
                    "{reason}. Project changed on disk. Check the refreshed state and retry the action."
                )
            }
            Ok(CommitOutcome::NeedsConfirmation { plan, blockers, .. }) if !blockers.is_empty() => {
                return Ok(SaveOutcome::Confirm(Confirmation { plan, blockers }));
            }
            Ok(CommitOutcome::NeedsConfirmation { .. }) => {
                "Native configuration changed on disk. Check the refreshed state and retry the action."
                    .into()
            }
            Ok(CommitOutcome::Partial {
                summary,
                pending,
                error,
            }) => {
                if matches!(plan.intent, MutationIntent::ReconcileItem { .. } | MutationIntent::ReconcilePresetPair { .. } | MutationIntent::DisableMissingMcp { .. }) {
                    self.edits.clear();
                } else {
                    summary.retain_pending(&mut self.edits);
                }
                format!(
                    "Apply interrupted: {error}\nCompleted: {}\nPending: {}",
                    agent_env::engine::format_summary(&summary, None),
                    pending.join(", ")
                )
            }
            Err(e) => format!("Apply failed: {e}"),
        };
        self.reload_required = true;
        match reload(self) {
            Ok(()) => Err(message),
            Err(e) => Err(format!("{message}\nReload failed: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_env::config::Manifest;
    use commands::SelectionChange::{DisableServer, EnablePreset, EnableServer};

    fn reload_fixture(project: &mut Project) -> Result<(), String> {
        project.refresh_with_catalog(project.catalog.clone())
    }

    fn acquire_lock(root: &std::path::Path) -> agent_env::fs_ops::ProjectLock {
        match agent_env::fs_ops::ProjectLock::try_acquire(root, &[]).unwrap() {
            agent_env::fs_ops::LockOutcome::Acquired(lock) => lock,
            agent_env::fs_ops::LockOutcome::Blocked(blocker) => {
                panic!("unexpected lock blocker: {blocker}")
            }
        }
    }

    fn save_registry(
        snapshot: &agent_env::mcp::registry::editor::Snapshot,
        edit: agent_env::mcp::registry::editor::Edit<'_>,
    ) -> (agent_env::mcp::registry::editor::Snapshot, Option<String>) {
        match snapshot.save(edit).unwrap() {
            agent_env::mcp::registry::editor::SaveOutcome::Saved { snapshot, created } => {
                (snapshot, created)
            }
            agent_env::mcp::registry::editor::SaveOutcome::Stale => panic!("unexpected stale save"),
            agent_env::mcp::registry::editor::SaveOutcome::Rejected(msg) => {
                panic!("unexpected rejected save: {msg}")
            }
        }
    }

    #[test]
    fn same_name_presets_toggle_together_and_preflight_both() {
        use agent_env::library::Kind;
        use std::fs;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let source = temp.path().join("fixture-skill");
        let registry = temp.path().join("mcp.toml");
        fs::create_dir_all(root.join(".codex")).unwrap();
        fs::create_dir(&source).unwrap();
        fs::write(source.join("SKILL.md"), "Fixture").unwrap();
        let definition = r#"version = 1
[servers.lookup.connection]
transport = "stdio"
command = "lookup"
[presets.mcp-research]
name = "Research"
members = ["lookup"]
"#;
        fs::write(&registry, definition).unwrap();
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "agents": [{"key":"codex","display_name":"Codex","installed":true,"enabled":true}],
            "skills": [{"name":"fixture-skill","path":source,"presets":["Research"]}],
            "presets": [{"name":"Research"}],
        }))
        .unwrap();
        let native = root.join(".codex/config.toml");
        fs::write(&native, "[mcp_servers.lookup]\ncommand = 'unmanaged'\n").unwrap();
        let mut project = Project::with_catalog(&root, catalog, registry.clone()).unwrap();
        let intent = |p: &Project, enabled| {
            p.preset_pair_intent("Research".into(), "mcp-research".into(), enabled)
        };
        project.stage(intent(&project, true)).unwrap();
        assert!(project.save_with_reload(reload_fixture).is_err());
        assert!(!Manifest::path_in(&root).exists());
        assert!(!root.join(".agents/skills/fixture-skill").exists());
        project.discard();

        fs::remove_file(&native).unwrap();
        reload_fixture(&mut project).unwrap();
        project
            .stage(project.item_intent(Kind::SkillPreset, "Research".into(), true))
            .unwrap();
        assert!(matches!(
            project.save_with_reload(reload_fixture).unwrap(),
            SaveOutcome::Saved
        ));
        project.stage(intent(&project, true)).unwrap();
        assert!(matches!(
            project.save_with_reload(reload_fixture).unwrap(),
            SaveOutcome::Saved
        ));
        let selected = Manifest::load(&root).unwrap();
        assert_eq!(
            selected.presets.enabled_keys().collect::<Vec<_>>(),
            ["Research"]
        );
        assert!(root.join(".agents/skills/fixture-skill/SKILL.md").is_file());
        assert!(
            fs::read_to_string(&native)
                .unwrap()
                .contains("mcp_servers.lookup")
        );

        project.stage(intent(&project, false)).unwrap();
        fs::write(&registry, definition.replace("Research", "Renamed")).unwrap();
        assert!(project.save_with_reload(reload_fixture).is_err());
        assert_eq!(Manifest::load(&root).unwrap(), selected);
        project.discard();

        fs::write(&registry, definition).unwrap();
        reload_fixture(&mut project).unwrap();
        project.stage(intent(&project, false)).unwrap();
        assert!(matches!(
            project.save_with_reload(reload_fixture).unwrap(),
            SaveOutcome::Saved
        ));
        let disabled = Manifest::load(&root).unwrap();
        assert!(disabled.presets.is_empty());
        assert!(!root.join(".agents/skills/fixture-skill").exists());
        assert!(
            !fs::read_to_string(&native)
                .unwrap_or_default()
                .contains("mcp_servers.lookup")
        );
    }

    #[test]
    fn refresh_preserves_edits_through_registry_and_agent_changes() {
        use agent_env::library::Kind;
        use agent_env_cli::tui::app::AppState;
        use std::fs;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let source = temp.path().join("source");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&source).unwrap();
        fs::write(source.join("SKILL.md"), "initial").unwrap();
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "agents":[{"key":"cursor","display_name":"Cursor","enabled":true,"installed":true,"project_relative_skills_dir":".cursor/skills"}],
            "skills":[{"name":"sample","path":source}],"presets":[]
        })).unwrap();
        let registry = temp.path().join("registry.toml");
        let definition =
            "version=1\n[servers.lookup.connection]\ntransport='stdio'\ncommand='noop'";
        fs::write(&registry, definition).unwrap();
        let mut desktop = Project::with_catalog(&root, catalog.clone(), registry.clone()).unwrap();
        let mut terminal =
            AppState::new_with_protected(&root, catalog.clone(), None, vec![]).unwrap();
        terminal.set_mcp_registry_path(registry.clone());
        for edit in [
            desktop.mcp_edit(EnableServer("lookup".into())),
            MutationIntent::EnableSkills(vec!["sample".into()]),
        ] {
            desktop.stage(edit.clone()).unwrap();
            terminal.begin_mutation(edit);
        }
        for contents in ["credential=PRIVATE_TEST_VALUE", "version=1"] {
            fs::write(&registry, contents).unwrap();
            reload_fixture(&mut desktop).unwrap();
            terminal.refresh_local().unwrap();
            assert!(desktop.dirty() && terminal.has_pending_changes());
            assert!(desktop.library()[&Kind::Skill]["sample"].pending);
            assert_eq!(desktop.library(), terminal.library);
            assert!(!desktop.plan.hard_blockers.is_empty());
            assert!(terminal.toast.is_some());
            let error = desktop.save_with_reload(reload_fixture).unwrap_err();
            assert!(!error.contains("PRIVATE_TEST_VALUE"));
            assert!(!Manifest::path_in(&root).exists());
        }
        fs::write(&registry, definition).unwrap();
        reload_fixture(&mut desktop).unwrap();
        terminal.refresh_local().unwrap();
        assert!(desktop.plan.hard_blockers.is_empty());
        assert_eq!(desktop.library(), terminal.library);
        desktop
            .stage(MutationIntent::DisableAgents(vec!["cursor".into()]))
            .unwrap();
        let mut changed = catalog.clone();
        changed.agents[0].enabled = false;
        desktop.refresh_with_catalog(changed).unwrap();
        assert!(
            desktop
                .plan
                .hard_blockers
                .iter()
                .any(|b| b.to_string().contains("cursor"))
        );
        desktop.refresh_with_catalog(catalog.clone()).unwrap();
        desktop.save_with_reload(reload_fixture).unwrap();
        let deployed = root.join(".agents/skills/sample/SKILL.md");
        assert_eq!(fs::read_to_string(&deployed).unwrap(), "initial");
        fs::write(source.join("SKILL.md"), "updated").unwrap();
        reload_fixture(&mut desktop).unwrap();
        desktop
            .stage(MutationIntent::UpdateSkills(vec!["sample".into()]))
            .unwrap();
        assert!(!desktop.plan.manifest_changed);
        desktop
            .stage(MutationIntent::EnableAgents(vec!["cursor".into()]))
            .unwrap();
        reload_fixture(&mut desktop).unwrap();
        assert!(desktop.library()[&Kind::Skill]["sample"].pending);
        fs::write(Manifest::path_in(&root), "malformed = [").unwrap();
        let rows = desktop.library();
        assert!(reload_fixture(&mut desktop).is_err());
        assert_eq!(desktop.library(), rows);
        desktop
            .saved_plan
            .initial_manifest
            .save(&root, &[])
            .unwrap();
        reload_fixture(&mut desktop).unwrap();
        desktop
            .save_with_reload(|_| Err("fixture reload failed".into()))
            .unwrap_err();
        assert_eq!(fs::read_to_string(&deployed).unwrap(), "updated");
        assert!(desktop.reload_required && !desktop.dirty());
        assert!(desktop.save_with_reload(reload_fixture).is_err());
        assert!(
            desktop
                .stage(MutationIntent::Sync { update: false })
                .is_err()
        );
        reload_fixture(&mut desktop).unwrap();
        assert!(!desktop.reload_required);
        fs::write(&deployed, "personal edits").unwrap();
        reload_fixture(&mut desktop).unwrap();
        desktop
            .stage(MutationIntent::UpdateSkills(vec!["sample".into()]))
            .unwrap();
        assert!(!desktop.plan.confirmable_blockers.is_empty());
        let SaveOutcome::Confirm(first) = desktop.save_with_reload(reload_fixture).unwrap() else {
            panic!("expected edit loss confirmation")
        };
        fs::write(&deployed, "second local edit").unwrap();
        let SaveOutcome::Confirm(second) = desktop
            .commit(Some(first), &mut FaultHook::None, reload_fixture)
            .unwrap()
        else {
            panic!("expected changed fingerprint")
        };
        assert_eq!(fs::read_to_string(&deployed).unwrap(), "second local edit");
        assert!(matches!(
            desktop
                .commit(Some(second), &mut FaultHook::None, reload_fixture)
                .unwrap(),
            SaveOutcome::Saved
        ));
        assert_eq!(fs::read_to_string(&deployed).unwrap(), "updated");
    }

    #[test]
    fn retry_keeps_partial_updates_and_replans_after_stale_or_failed_save() {
        use agent_env::{ledger::StateLedger, library::Kind};
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let source = dir.path().join("library");
        fs::create_dir(&root).unwrap();
        for id in ["first", "last"] {
            let path = source.join(id);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("SKILL.md"), "one").unwrap();
        }
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "skills": [
                {"name": "first", "path": source.join("first")},
                {"name": "last", "path": source.join("last")}
            ],
            "presets": [], "agents": []
        }))
        .unwrap();
        let mut p = Project::with_catalog(&root, catalog, dir.path().join("registry")).unwrap();
        p.select_item(Kind::Skill, "last", true).unwrap();
        p.save_with_reload(reload_fixture).unwrap();
        let manifest = Manifest::path_in(&root);
        let original = fs::read(&manifest).unwrap();
        let deployed = |id: &str| root.join(".agents/skills").join(id).join("SKILL.md");
        fs::write(source.join("last/SKILL.md"), "two").unwrap();
        reload_fixture(&mut p).unwrap();
        p.select_item(Kind::Skill, "first", true).unwrap();
        p.stage(MutationIntent::UpdateSkills(vec!["last".into()]))
            .unwrap();
        let error = p
            .commit(None, &mut FaultHook::FailManifestWrite, reload_fixture)
            .unwrap_err();
        assert!(error.contains("FailManifestWrite"));
        assert_eq!(fs::read(&manifest).unwrap(), original);
        assert!(!deployed("first").exists());
        fs::write(&manifest, [original.as_slice(), b"\n# external\n"].concat()).unwrap();
        assert!(
            p.save_with_reload(reload_fixture)
                .unwrap_err()
                .contains(".agent-env.toml")
        );
        let mut ledger = StateLedger::load(&root).unwrap();
        ledger.deployed.get_mut("last").unwrap().deployed_at = "2026-01-01T00:00:00Z".into();
        ledger.save(&acquire_lock(&root), &[]).unwrap();
        assert!(
            p.save_with_reload(reload_fixture)
                .unwrap_err()
                .contains(".agent-env.lock")
        );
        assert!(p.dirty() && !deployed("first").exists());
        let partial = p
            .commit(None, &mut FaultHook::FailAfterNthSkill(1), reload_fixture)
            .unwrap_err();
        assert!(
            partial.contains("FailAfterNthSkill")
                && partial.contains("first")
                && partial.contains("last")
        );
        assert_eq!(fs::read_to_string(deployed("first")).unwrap(), "one");
        assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "one");
        assert!(
            p.edits
                .iter()
                .any(|edit| matches!(edit, MutationIntent::UpdateSkills(ids) if ids == &["last"]))
        );
        assert!(!p.plan.manifest_changed);
        p.save_with_reload(reload_fixture).unwrap();
        assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "two");
        p.stage(MutationIntent::Sync { update: false }).unwrap();
        assert!(p.plan.skill_ops.is_empty());
        p.discard();
        for id in ["first", "last"] {
            fs::write(source.join(id).join("SKILL.md"), "three").unwrap();
        }
        reload_fixture(&mut p).unwrap();
        p.stage(MutationIntent::Sync { update: true }).unwrap();
        let manifest_before = fs::read(&manifest).unwrap();
        assert!(
            p.commit(None, &mut FaultHook::FailAfterNthSkill(1), reload_fixture)
                .is_err()
        );
        assert_eq!(fs::read(&manifest).unwrap(), manifest_before);
        assert_eq!(p.plan.skill_ops.len(), 1);
        assert_eq!(p.plan.skill_ops[0].skill, "last");
        p.save_with_reload(reload_fixture).unwrap();
        assert_eq!(fs::read_to_string(deployed("last")).unwrap(), "three");
        p.stage(MutationIntent::SetGitignore { enabled: false })
            .unwrap();
        p.save_with_reload(reload_fixture).unwrap();
        p.stage(MutationIntent::Sync { update: false }).unwrap();
        assert!(!p.plan.has_changes());
        let mut external = fs::read(&manifest).unwrap();
        external.extend_from_slice(b"# edited after Sync\n");
        fs::write(&manifest, &external).unwrap();
        assert!(
            p.save_with_reload(reload_fixture)
                .unwrap_err()
                .contains(".agent-env.toml")
        );
        assert!(p.dirty());
        assert_eq!(fs::read(&manifest).unwrap(), external);
    }

    #[test]
    fn managed_native_file_and_skill_link_stay_at_open_snapshot_until_reload() {
        use agent_env::{
            fs_ops::ProjectLock,
            library::Kind,
            mcp::{
                journal::{Fingerprint, State},
                paths::Target,
            },
        };
        use agent_env_cli::tui::app::AppState;
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("project");
        let source = tmp.path().join("source");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&source).unwrap();
        fs::write(source.join("SKILL.md"), "fixture").unwrap();
        let catalog: Catalog=serde_json::from_value(serde_json::json!({
            "agents":[{"key":"cursor","display_name":"Cursor","installed":true,"enabled":true,"project_relative_skills_dir":".cursor/skills"},
                      {"key":"codex","display_name":"Codex","installed":true,"enabled":true}],
            "skills":[{"name":"sample","path":source},{"name":"new","path":source}], "presets":[]
        })).unwrap();
        let registry = tmp.path().join("registry.toml");
        fs::write(&registry, "invalid = [").unwrap();
        let mut desktop = Project::with_catalog(&root, catalog.clone(), registry.clone()).unwrap();
        assert!(!desktop.plan.warnings.is_empty());
        desktop.select_item(Kind::Skill, "sample", true).unwrap();
        desktop.save_with_reload(reload_fixture).unwrap();
        let mut manifest = Manifest::load(&root).unwrap();
        manifest.mcps.enable("retired");
        manifest.save(&root, &[]).unwrap();
        let mut journal = State::default();
        journal
            .owned
            .entry(Target::Codex)
            .or_default()
            .insert("retired".into(), Fingerprint::from_bytes(b"seed"));
        journal.save(&acquire_lock(&root), &[]).unwrap();
        fs::create_dir(root.join(".codex")).unwrap();
        let native = root.join(Target::Codex.relative_path());
        fs::write(&native, "[mcp_servers.retired]\ncommand='old'").unwrap();
        let mut desktop = Project::with_catalog(&root, catalog.clone(), registry.clone()).unwrap();
        desktop.select_item(Kind::Skill, "new", true).unwrap();
        assert!(desktop.save_with_reload(reload_fixture).is_err());
        desktop.select_item(Kind::Skill, "new", false).unwrap();
        assert!(!desktop.dirty());
        fs::write(&registry, "version=1").unwrap();
        reload_fixture(&mut desktop).unwrap();
        let mut terminal = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
        terminal.set_mcp_registry_path(registry);
        let snapshot = desktop.plan.mcp.as_ref().unwrap().files[0]
            .snapshot
            .unwrap();
        let saved = fs::read(Manifest::path_in(&root)).unwrap();
        let ledger = fs::read(root.join(ProjectLock::REL_PATH)).unwrap();
        let link = root.join(".cursor/skills/sample");
        fs::remove_file(&link).unwrap();
        fs::write(&native, "[mcp_servers.retired]\ncommand='changed'").unwrap();
        let edit = MutationIntent::EnableSkills(vec!["new".into()]);
        desktop.stage(edit.clone()).unwrap();
        terminal.begin_mutation(edit.clone());
        assert_eq!(desktop.library(), terminal.library);
        assert!(!desktop.library()[&Kind::Skill]["sample"].repair);
        desktop.discard();
        assert!(!desktop.library()[&Kind::Skill]["sample"].repair);
        desktop.stage(edit).unwrap();
        assert_eq!(
            desktop.plan.mcp.as_ref().unwrap().files[0].snapshot,
            Some(snapshot)
        );
        let err = desktop.save_with_reload(reload_fixture).unwrap_err();
        assert!(err.contains("changed on disk"), "{err}");
        terminal.refresh_local().unwrap();
        assert_eq!(desktop.library(), terminal.library);
        assert!(desktop.library()[&Kind::Skill]["sample"].repair);
        assert!(desktop.library()[&Kind::Skill]["new"].pending);
        assert_ne!(
            desktop.plan.mcp.as_ref().unwrap().files[0].snapshot,
            Some(snapshot)
        );
        assert_eq!(fs::read(Manifest::path_in(&root)).unwrap(), saved);
        assert_eq!(fs::read(root.join(ProjectLock::REL_PATH)).unwrap(), ledger);
        assert!(!link.exists() && !root.join(".agents/skills/new").exists());
        assert_eq!(
            fs::read_to_string(native).unwrap(),
            "[mcp_servers.retired]\ncommand='changed'"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_mcp_collision_and_revised_edit_loss_require_a_fresh_save() {
        use agent_env::{library::Kind, mcp::plan::DeploymentStatus};
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("project");
        let native = root.join(".codex/config.toml");
        fs::create_dir_all(native.parent().unwrap()).unwrap();
        let registry = tmp.path().join("mcp.toml");
        fs::write(
            &registry,
            "version=1\n[servers.tool.connection]\ntransport='stdio'\ncommand='fixture'\n",
        )
        .unwrap();
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "agents": [{"key":"codex","display_name":"Codex","installed":true,"enabled":true}],
            "skills": [], "presets": [],
        }))
        .unwrap();
        let write_native = |command: &str| {
            fs::write(
                &native,
                format!("model = 'fixture-model'\n[mcp_servers.tool]\ncommand='{command}'\n"),
            )
            .unwrap();
        };
        write_native("unmanaged");
        let mut project = Project::with_catalog(&root, catalog, registry).unwrap();
        project.select_item(Kind::McpServer, "tool", true).unwrap();
        let deployment = &project.plan.mcp.as_ref().unwrap().files[0].statuses;
        assert_eq!(deployment["tool"], DeploymentStatus::UnmanagedConflict);
        let message = project.save_with_reload(reload_fixture).unwrap_err();
        assert!(
            message.contains("unmanaged entry does not match"),
            "{message}"
        );
        assert!(!Manifest::path_in(&root).exists());
        assert!(!root.join(".agent-env.lock").exists());

        write_native("fixture");
        reload_fixture(&mut project).unwrap();
        assert!(matches!(
            project.save_with_reload(reload_fixture).unwrap(),
            SaveOutcome::Saved
        ));

        write_native("local-edit");
        reload_fixture(&mut project).unwrap();
        project
            .stage(MutationIntent::Sync { update: false })
            .unwrap();
        let SaveOutcome::Confirm(confirmation) = project.save_with_reload(reload_fixture).unwrap()
        else {
            panic!("restoring an edited native command should request approval");
        };
        write_native("fixture");
        let original = fs::read(&native).unwrap();
        let message = project
            .commit(Some(confirmation), &mut FaultHook::None, reload_fixture)
            .unwrap_err();
        assert!(message.contains("retry the action"), "{message}");
        assert!(project.dirty());
        assert_eq!(fs::read(&native).unwrap(), original);
        assert!(matches!(
            project.save_with_reload(reload_fixture).unwrap(),
            SaveOutcome::Saved
        ));
    }

    #[test]
    fn project_edits_are_staged_and_saved_through_the_shared_engine() {
        let dir = tempfile::tempdir().unwrap();
        let registry = dir.path().join("registry.toml");
        std::fs::write(
            &registry,
            r#"
version = 1
[servers.lookup.connection]
transport = "stdio"
command = "lookup"
[presets.research]
members = ["lookup"]
"#,
        )
        .unwrap();
        let second = tempfile::tempdir().unwrap();
        let other =
            Project::with_catalog(second.path(), Catalog::default(), registry.clone()).unwrap();
        let mut p = Project::with_catalog(dir.path(), Catalog::default(), registry).unwrap();
        p.stage(p.mcp_edit(EnablePreset("research".into())))
            .unwrap();
        assert!(
            p.library()[&agent_env::library::Kind::McpServer]["lookup"]
                .draft
                .enabled
        );
        p.stage(p.mcp_edit(DisableServer("lookup".into()))).unwrap();
        assert!(!Manifest::path_in(dir.path()).exists());
        p.save_with_reload(reload_fixture).unwrap();
        let saved = Manifest::load(dir.path()).unwrap();
        assert_eq!(
            saved.presets.enabled_keys().collect::<Vec<_>>(),
            ["research"]
        );
        assert_eq!(saved.mcps.disabled_keys().collect::<Vec<_>>(), ["lookup"]);
        let terminal = agent_env_cli::tui::app::AppState::new_with_protected(
            dir.path(),
            Catalog::default(),
            None,
            vec![],
        )
        .unwrap();
        assert_eq!(terminal.manifest, p.plan.target_manifest);
        assert!(
            !other.library()[&agent_env::library::Kind::McpServer]["lookup"]
                .draft
                .enabled
        );
        assert!(!Manifest::path_in(second.path()).exists());
        p.stage(p.mcp_edit(EnableServer("lookup".into()))).unwrap();
        p.save_with_reload(reload_fixture).unwrap();
        assert_eq!(
            Manifest::load(dir.path())
                .unwrap()
                .mcps
                .enabled_keys()
                .collect::<Vec<_>>(),
            ["lookup"]
        );
        p.stage(MutationIntent::Sync { update: false }).unwrap();
        assert!(p.dirty());
        p.save_with_reload(reload_fixture).unwrap();
        assert!(!p.dirty());
    }
    #[test]
    fn desktop_and_terminal_share_library_contract() {
        use agent_env::library::Kind::*;
        use agent_env::library::StatusFilter::*;
        use agent_env_cli::tui::app::{AppState, ListItem};
        use std::fs;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let source = temp.path().join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("SKILL.md"), "fixture").unwrap();
        let local = root.join(".agents/skills/local");
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join("SKILL.md"), "personal").unwrap();
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "agents": [], "presets": [{"name":"first"},{"name":"second"}],
            "skills":[{"name":"lookup","path":source,"presets":["first","second"],"deployed_to":["global"]}]
        })).unwrap();
        let registry = temp.path().join("registry.toml");
        fs::write(
            &registry,
            r#"
version = 1
[servers.lookup-service]
name = "lookup"
[servers.lookup-service.connection]
transport = "stdio"
command = "lookup"
[servers.inherited.connection]
transport = "stdio"
command = "inherited"
[presets.work]
members = ["lookup-service", "inherited"]
"#,
        )
        .unwrap();
        let mut manifest = Manifest::default();
        manifest.mcps.disable("missing");
        manifest.mcps.disable("lookup-service");
        manifest.presets.enable("retired");
        manifest.presets.enable("work");
        manifest.save(&root, &[]).unwrap();
        let mut desktop = Project::with_catalog(&root, catalog.clone(), registry.clone()).unwrap();
        let mut terminal = AppState::new_with_protected(&root, catalog, None, vec![]).unwrap();
        terminal.set_mcp_registry_path(registry);
        let rows = desktop.library();
        assert_eq!(rows, terminal.library);
        // Expected filter membership is independent of either frontend.
        for (kind, id, enabled, available, repair, global) in [
            (Skill, "lookup", false, true, false, true),
            (Skill, "local", false, false, false, false),
            (SkillPreset, "first", false, true, false, false),
            (McpServer, "missing", false, false, true, false),
            (McpServer, "lookup-service", false, false, false, false),
            (SkillPreset, "retired", true, false, true, false),
            (McpPreset, "work", true, false, false, false),
        ] {
            let row = &rows[&kind][id];
            assert!(!row.pending);
            for (filter, expected) in [
                (All, true),
                (ProjectEnabled, enabled),
                (Available, available),
                (DriftedOrNeedRepair, repair),
                (Global, global),
            ] {
                assert_eq!(row.matches(filter), expected, "{kind:?}/{id}/{filter:?}");
            }
        }
        assert!(!rows[&Skill]["local"].editable);
        assert_eq!(rows[&McpServer]["lookup-service"].label, "lookup");
        for id in ["first", "second"] {
            assert!(rows[&SkillPreset][id].members.contains("lookup"));
        }
        terminal.status_filter = DriftedOrNeedRepair;
        terminal.rebuild_filtered_items();
        assert!(
            terminal
                .filtered_items
                .iter()
                .any(|i| matches!(i,ListItem::McpServer{id,..} if id == "missing"))
        );
        for edit in [
            MutationIntent::UpdateSkills(vec!["lookup".into()]),
            MutationIntent::EnablePresets(vec!["first".into()]),
        ] {
            desktop.stage(edit.clone()).unwrap();
            terminal.begin_mutation(edit);
            let rows = desktop.library();
            assert_eq!(rows, terminal.library);
            assert!(rows[&Skill]["lookup"].pending);
            assert!(!rows[&Skill]["lookup"].repair);
            assert!(!rows[&McpServer]["lookup-service"].pending);
        }
        assert!(terminal.library[&Skill]["lookup"].draft.enabled);
        assert!(!terminal.library[&Skill]["lookup"].draft.direct);
        for change in [
            DisableServer("inherited".into()),
            EnableServer("inherited".into()),
        ] {
            let edit = desktop.mcp_edit(change);
            desktop.stage(edit.clone()).unwrap();
            terminal.begin_mutation(edit);
        }
        assert_eq!(desktop.library(), terminal.library);
        let pinned = &terminal.library[&McpServer]["inherited"];
        assert!(pinned.saved.enabled && pinned.draft.enabled && pinned.draft.direct);
        assert!(!pinned.saved.direct);
        assert!(pinned.pending);
        let remove = desktop.mcp_edit(commands::SelectionChange::DisablePreset("retired".into()));
        desktop.stage(remove.clone()).unwrap();
        terminal.begin_mutation(remove);
        assert_eq!(desktop.library(), terminal.library);
        let retired = &terminal.library[&SkillPreset]["retired"];
        assert!(retired.pending && retired.repair && !retired.draft.enabled);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn missing_preset_cleanup_is_mcp_only_and_rechecks_registry() {
        use agent_env::library::Kind;
        use agent_env::mcp::registry::{
            Connection, Server,
            editor::{Edit, Snapshot},
        };
        use std::fs;

        let home = tempfile::tempdir().unwrap();
        let project_dir = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.toml");
        let source = home.path().join("skill-source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("SKILL.md"), "fixture").unwrap();
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "agents": [{"key":"codex","display_name":"Codex","installed":true,"enabled":true}],
            "skills": [{"name":"pending","path":source}], "presets": [],
        }))
        .unwrap();
        let server_def = |name: &str| Server {
            name: Some(name.into()),
            description: None,
            connection: Connection::Stdio {
                command: "fixture".into(),
                args: vec![],
                env: Default::default(),
            },
        };
        let (registry, server) = save_registry(
            &Snapshot::read(&path).unwrap(),
            Edit::Server(None, server_def("Research")),
        );
        let (registry, other) = save_registry(&registry, Edit::Server(None, server_def("Keep")));
        let (registry, preset) = save_registry(&registry, Edit::AddPreset);
        let server = server.unwrap();
        let other = other.unwrap();
        let preset = preset.unwrap();
        let (registry, _) = save_registry(
            &registry,
            Edit::Member {
                preset: &preset,
                server: &server,
                enabled: true,
            },
        );
        let original = fs::read(&path).unwrap();
        let mut project = Project::with_catalog(project_dir.path(), catalog, path.clone()).unwrap();
        project
            .stage(project.item_intent(Kind::McpPreset, preset.clone(), true))
            .unwrap();
        assert!(matches!(
            project.save_with_reload(reload_fixture).unwrap(),
            SaveOutcome::Saved
        ));
        project
            .stage(project.item_intent(Kind::McpServer, other.clone(), true))
            .unwrap();
        assert!(matches!(
            project.save_with_reload(reload_fixture).unwrap(),
            SaveOutcome::Saved
        ));
        let mut manifest = Manifest::load(project_dir.path()).unwrap();
        manifest.skills.enable("pending");
        manifest.save(project_dir.path(), &[]).unwrap();
        registry.save(Edit::DeletePreset(&preset)).unwrap();
        let removed = fs::read(&path).unwrap();
        reload_fixture(&mut project).unwrap();
        let ids = project.missing_enabled(Kind::McpPreset);
        assert_eq!(ids, ["New preset".to_owned()].into());
        project
            .stage(project.disable_missing(Kind::McpPreset, ids.clone()))
            .unwrap();
        fs::write(&path, original).unwrap();
        assert!(project.save_with_reload(reload_fixture).is_err());
        assert!(
            Manifest::load(project_dir.path())
                .unwrap()
                .presets
                .is_enabled("New preset")
        );
        project.discard();
        fs::write(&path, removed).unwrap();
        reload_fixture(&mut project).unwrap();
        project
            .stage(project.disable_missing(Kind::McpPreset, ids))
            .unwrap();
        assert!(matches!(
            project.save_with_reload(reload_fixture).unwrap(),
            SaveOutcome::Saved
        ));
        let native = fs::read_to_string(project_dir.path().join(".codex/config.toml")).unwrap();
        assert!(!native.contains(&server));
        assert!(native.contains(&other));
        assert!(!project_dir.path().join(".agents/skills/pending").exists());
        let after = Manifest::load(project_dir.path()).unwrap();
        assert_eq!(after.skills, manifest.skills);
        assert!(after.presets.is_empty());
        assert_eq!(
            project.display_message(&format!("{other}: deployment unchanged")),
            "Keep: deployment unchanged"
        );
    }

    #[test]
    fn server_status_counts_uninspected_targets_and_pending_recovery() {
        use agent_env::library::{Kind, StatusFilter};
        use agent_env::mcp::journal::{EntryState, Ownership, Transition};
        use agent_env::mcp::paths::Target;
        use agent_env::mcp::plan::{Action, ActionKind, DeploymentStatus, FilePlan, Plan};

        let tmp = tempfile::tempdir().unwrap();
        let registry = tmp.path().join("registry.toml");
        std::fs::write(
            &registry,
            "version=1\n[servers.lookup.connection]\ntransport='stdio'\ncommand='lookup'\n",
        )
        .unwrap();
        let mut manifest = Manifest::default();
        manifest.mcps.enable("lookup");
        manifest.save(tmp.path(), &[]).unwrap();
        let mut p = Project::with_catalog(tmp.path(), Catalog::default(), registry).unwrap();
        let mut plan = Plan::default();
        let file = |target, status| FilePlan {
            target,
            snapshot: None,
            pending: false,
            actions: vec![],
            statuses: [("lookup".into(), status)].into(),
            replacement: None,
        };
        let mut check = |plan: &Plan, label: &str, repair: bool, selected: bool| {
            if !selected {
                p.saved_plan.initial_manifest.mcps.clear();
                p.plan.target_manifest.mcps.clear();
            }
            p.saved_plan.mcp = Some(plan.clone());
            let rows = p.library();
            let row = &rows[&Kind::McpServer]["lookup"];
            assert_eq!(row.status(Kind::McpServer, &rows), label);
            assert_eq!(row.matches(StatusFilter::DriftedOrNeedRepair), repair);
        };
        check(&plan, "No eligible target", false, true);
        plan.eligible_targets.insert(Target::Codex);
        check(&plan, "Status unknown", true, true);
        plan.eligible_targets.insert(Target::ClaudeCode);
        plan.files
            .push(file(Target::ClaudeCode, DeploymentStatus::InSync));
        check(&plan, "Mixed", true, true);
        plan.files
            .push(file(Target::Codex, DeploymentStatus::UnsupportedMapping));
        check(&plan, "Mixed", true, true);
        plan.files.pop();
        plan.eligible_targets.remove(&Target::Codex);
        check(&plan, "Deployed", false, true);
        plan.files[0].actions.push(Action {
            server: "lookup".into(),
            kind: ActionKind::Recover,
            transition: Transition {
                before: EntryState::Absent,
                after: EntryState::Absent,
                ownership: Ownership::Removed,
                approved: false,
            },
            confirm: false,
            discarded_fields: vec![],
        });
        check(&plan, "Needs repair", true, true);
        plan.files = vec![file(Target::ClaudeCode, DeploymentStatus::UnresolvedPreset)];
        check(&plan, "Needs repair", true, false);
    }
}
