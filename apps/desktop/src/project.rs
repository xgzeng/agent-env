//! Project edits staged against the shared Rust planner.

use std::collections::BTreeSet;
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
            plan,
        })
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
            && !edits
                .iter()
                .any(|e| matches!(e, MutationIntent::Sync { .. }))
        {
            edits.clear();
        }
        self.edits = edits;
        self.plan = plan;
        Ok(())
    }

    pub fn mcp_edit(&self, change: commands::SelectionChange) -> MutationIntent {
        MutationIntent::McpSelection {
            change,
            registry_path: self.registry_path.clone(),
        }
    }

    pub fn enabled_servers(&self, saved: bool) -> BTreeSet<String> {
        let config = if saved {
            &self.plan.initial_manifest.mcp
        } else {
            &self.plan.target_manifest.mcp
        };
        self.registry.selection(config).enabled_servers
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
        assert!(p.enabled_servers(false).contains("lookup"));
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
        assert!(other.enabled_servers(false).is_empty());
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
}
