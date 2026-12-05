//! Project edits staged against the shared Rust planner.

use agent_env::library::{self, Rows, Snapshot};
use std::path::{Path, PathBuf};

use agent_env::engine::plan::plan_project_draft;
use agent_env::engine::{CommitOutcome, MutationIntent, PlannedMutation, commit_mutation};
use agent_env::mcp::{commands, registry};
use agent_env::skills_manager::{Catalog, load_catalog};

pub struct Project {
    pub root: PathBuf,
    pub plan: PlannedMutation,
    pub catalog: Catalog,
    pub registry: registry::Registry,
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
        let registry = registry::load(&registry_path)
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let edits = Vec::new();
        let plan = plan_project_draft(
            &root,
            &catalog,
            MutationIntent::Batch(vec![]),
            Some(&registry_path),
            &protected,
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            root,
            catalog,
            protected,
            registry_path,
            registry,
            edits,
            saved_plan: plan.clone(),
            plan,
        })
    }

    pub fn discard(&mut self) {
        self.edits.clear();
        self.plan.clone_from(&self.saved_plan);
    }

    pub fn dirty(&self) -> bool {
        !self.edits.is_empty()
    }

    pub fn stage(&mut self, intent: MutationIntent) -> Result<(), String> {
        let mut edits = self.edits.clone();
        edits.push(intent);
        let plan = plan_project_draft(
            &self.root,
            &self.catalog,
            MutationIntent::Batch(edits.clone()),
            Some(&self.registry_path),
            &self.protected,
        )
        .map_err(|e| e.to_string())?;
        if self.plan.toml_snapshot != plan.toml_snapshot
            || self.plan.ledger_snapshot != plan.ledger_snapshot
        {
            return Err("Project changed on disk. Reopen it to reload selections.".into());
        }
        if !plan.manifest_changed
            && plan.hard_blockers.is_empty()
            && !edits.iter().any(|e| {
                matches!(
                    e,
                    MutationIntent::Sync { .. } | MutationIntent::UpdateSkills(_)
                )
            })
        {
            edits.clear();
        }
        self.edits = edits;
        self.plan = plan;
        Ok(())
    }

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

    pub fn mcp_edit(&self, change: commands::SelectionChange) -> MutationIntent {
        MutationIntent::McpSelection {
            change,
            registry_path: self.registry_path.clone(),
        }
    }

    pub fn library(&self) -> Rows {
        library::rows(
            &self.catalog,
            Some(&self.registry),
            Snapshot {
                manifest: &self.plan.initial_manifest,
                state: &self.plan.initial_state,
            },
            Snapshot {
                manifest: &self.plan.target_manifest,
                state: &self.plan.target_state,
            },
            self.saved_plan.mcp.as_ref(),
            &self.edits,
        )
    }

    pub fn save(&mut self) -> Result<(), String> {
        if !self.dirty() {
            return Ok(());
        }
        let result = commit_mutation(&self.root, &self.catalog, &self.plan, None, false)
            .map_err(|e| e.to_string())?;
        match result {
            CommitOutcome::Applied(_) => {
                self.edits.clear();
                *self = Self::with_catalog(
                    &self.root,
                    self.catalog.clone(),
                    self.registry_path.clone(),
                )
                .map_err(|e| format!("Saved. Reload failed: {e}"))?;
                Ok(())
            }
            CommitOutcome::HardBlocked(items) => Err(items
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")),
            CommitOutcome::NeedsConfirmation { blockers, .. } => {
                let details = blockers
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n");
                Err(format!(
                    "Additional confirmation required. Resolve in the TUI or reload the project. {details}"
                ))
            }
            CommitOutcome::Partial {
                summary,
                pending,
                error,
            } => Err(format!(
                "Save interrupted: {error}. Manifest saved: {}. Pending: {}",
                summary.manifest_written,
                pending.join(", ")
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_env::config::Manifest;
    use commands::SelectionChange::{DisableServer, EnablePreset, EnableServer};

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
        p.save().unwrap();
        let saved = Manifest::load(dir.path()).unwrap();
        assert_eq!(saved.mcp.presets.enabled, ["research"]);
        assert_eq!(saved.mcp.servers.disabled, ["lookup"]);
        let terminal = agent_env::tui::app::AppState::new_with_protected(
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
        p.save().unwrap();
        assert_eq!(
            Manifest::load(dir.path()).unwrap().mcp.servers.enabled,
            ["lookup"]
        );
        p.stage(MutationIntent::Sync { update: false }).unwrap();
        assert!(p.dirty());
        p.save().unwrap();
        assert!(!p.dirty());
    }
    #[test]
    fn desktop_and_terminal_share_library_contract() {
        use agent_env::library::Kind::*;
        use agent_env::library::StatusFilter::*;
        use agent_env::tui::app::{AppState, ListItem};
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
        let mut manifest = Manifest {
            version: 2,
            ..Manifest::default()
        };
        manifest.mcp.servers.disabled = vec!["missing".into(), "lookup-service".into()];
        manifest.mcp.presets.enabled = vec!["retired".into(), "work".into()];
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
            (McpPreset, "retired", true, false, true, false),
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
        assert_eq!(
            rows[&McpServer]["lookup-service"].label,
            "lookup (lookup-service)"
        );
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
        let retired = &terminal.library[&McpPreset]["retired"];
        assert!(retired.pending && retired.repair && !retired.draft.enabled);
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
        let mut manifest = Manifest {
            version: 2,
            ..Manifest::default()
        };
        manifest.mcp.servers.enabled.push("lookup".into());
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
                p.plan.initial_manifest.mcp.servers.enabled.clear();
                p.plan.target_manifest.mcp.servers.enabled.clear();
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
