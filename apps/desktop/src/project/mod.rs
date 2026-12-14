//! Project snapshots and mutations through the shared Rust planner.

#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use agent_env::blocker::ConfirmableBlocker;
use agent_env::engine::exec::{FaultHook, commit_mutation_with_hook};
use agent_env::engine::plan::DraftSnapshot;
use agent_env::engine::{CommitOutcome, MutationIntent, PlannedMutation};
use agent_env::library::{self, Rows, Snapshot};
use agent_env::mcp::{commands, registry};
use agent_env::skills_manager::{Catalog, load_catalog};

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

    pub(crate) fn with_catalog(
        path: &Path,
        catalog: Catalog,
        registry_path: PathBuf,
    ) -> Result<Self, String> {
        let root = path.canonicalize().map_err(|e| e.to_string())?;
        let protected = catalog.default_protected_paths();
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
            (Preset, true) => MutationIntent::EnablePresets(vec![id]),
            (Preset, false) => MutationIntent::DisablePresets(vec![id]),
            (McpServer, true) => self.mcp_edit(EnableServer(id)),
            (McpServer, false) => self.mcp_edit(DisableServer(id)),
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

    /// Returns all defined registry MCP servers currently enabled in this project.
    pub fn enabled_mcp_servers(&self) -> Vec<(&str, &registry::Server)> {
        let Some(registry) = self.registry() else {
            return Vec::new();
        };
        let selection = registry.selection(&self.plan.target_manifest);
        selection
            .enabled_servers
            .into_iter()
            .filter_map(|id| {
                registry
                    .servers
                    .get_key_value(&id)
                    .map(|(k, v)| (k.as_str(), v))
            })
            .collect()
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

    pub fn missing_enabled(&self, kind: library::Kind) -> BTreeSet<String> {
        self.registry().map_or_else(Default::default, |registry| {
            registry.missing_enabled(&self.saved_plan.initial_manifest, kind)
        })
    }

    pub fn disable_missing(&self, kind: library::Kind, ids: BTreeSet<String>) -> MutationIntent {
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

    pub fn mcp_label<'a>(&'a self, kind: library::Kind, id: &'a str) -> &'a str {
        let registry = self.registry();
        match kind {
            library::Kind::Preset => registry.and_then(|r| r.find_preset(id)).map_or(
                if registry::Registry::is_uuid_like(id) {
                    "Missing preset"
                } else {
                    id
                },
                |(_, p)| p.name.trim(),
            ),
            library::Kind::McpServer => registry
                .and_then(|r| r.servers.get(id))
                .map_or("Missing server", |s| s.display_name("Unnamed server")),
            library::Kind::Skill => "",
        }
    }

    pub fn display_message(&self, message: &str) -> String {
        match self.registry() {
            Some(reg) => reg.replace_uuid_labels(message),
            None => registry::Registry::default().replace_uuid_labels(message),
        }
    }

    pub fn saved_mcp(&self) -> Option<&agent_env::mcp::plan::Plan> {
        self.saved_plan.mcp.as_ref()
    }

    pub fn library(&self) -> Rows {
        library::rows(
            self.snapshot.registry(),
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
                if matches!(
                    plan.intent,
                    MutationIntent::ReconcileItem { .. } | MutationIntent::DisableMissingMcp { .. }
                ) {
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
