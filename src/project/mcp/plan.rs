//! Read-only planning of MCP server additions, removals, ownership changes, and recovery.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};

use crate::agent::{self, AgentAdapter, McpEntry, RenderOutcome};
use crate::blocker::ConfirmableBlocker;
use crate::project::manifest::Manifest;

use super::journal::{
    EntryState, Fingerprint, Ownership, PendingFile, Recovery, State, Transition,
};
use crate::agent::mcp_capabilities::Capabilities;
use crate::mcp::McpServer;
use crate::project::selection::eligible_agents;
use crate::registry::{self, Registry};

/// Native MCP or ownership action shown to users during preview and review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionKind {
    /// Write a new managed entry.
    Create,
    /// Record ownership of an exactly matching existing entry.
    Adopt,
    /// Update a previously owned entry.
    Update,
    /// Remove a previously owned entry from the native configuration.
    Remove,
    /// Clear ownership of an entry that is already absent.
    Forget,
    /// Finish recording a previously interrupted write.
    Recover,
}

impl fmt::Display for ActionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Create => "Create",
            Self::Adopt => "Adopt",
            Self::Update => "Update",
            Self::Remove => "Remove",
            Self::Forget => "Clear missing ownership for",
            Self::Recover => "Recover ownership for",
        })
    }
}

/// A reviewable change bound to the whole observed and intended entry states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// Native MCP entry name (`server.name`) used verbatim in the agent config file.
    pub server: String,
    /// User-visible operation.
    pub kind: ActionKind,
    /// Exact before and after states and ownership effect.
    pub transition: Transition,
    /// Whether this action has a confirmable edit-loss condition.
    pub confirm: bool,
    /// Unrelated field names that removal would discard.
    pub discarded_fields: Vec<String>,
}

/// One agent snapshot and the combined MCP operations for that agent.
#[derive(Clone, PartialEq, Eq)]
pub struct FilePlan {
    /// Stable agent key (matching [`AgentAdapter::key`]).
    pub agent: &'static str,
    /// Complete source byte fingerprint, or absence.
    pub snapshot: Option<Fingerprint>,
    /// Whether a prior write or staging record still needs processing.
    pub pending: bool,
    /// All native and ownership actions for this agent.
    pub actions: Vec<Action>,
    /// Current state of entries with no executable action.
    pub statuses: BTreeMap<String, DeploymentStatus>,
    /// Native MCP mutations to apply (`Some` = add/update, `None` = remove).
    pub changes: BTreeMap<String, Option<McpServer>>,
}

impl fmt::Debug for FilePlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilePlan")
            .field("agent", &self.agent)
            .field("snapshot", &self.snapshot)
            .field("pending", &self.pending)
            .field("actions", &self.actions)
            .field("statuses", &self.statuses)
            .finish_non_exhaustive()
    }
}

/// Read-only deployment status for a server with no executable action for an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeploymentStatus {
    InSync,
    MissingDefinition,
    UnresolvedPreset,
    UnmanagedConflict,
    RecoveryConflict,
    UnsupportedMapping,
}

impl DeploymentStatus {
    /// Short status shown in CLI and TUI listings.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::InSync => "In sync",
            Self::MissingDefinition => "Retained (missing definition)",
            Self::UnresolvedPreset => "Retained (unresolved preset)",
            Self::UnmanagedConflict => "Unmanaged conflict",
            Self::RecoveryConflict => "Recovery conflict",
            Self::UnsupportedMapping => "Unsupported mapping",
        }
    }
}

/// Read-only registry, deployment, and recovery plan for the project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Agent plans in stable adapter order.
    pub files: Vec<FilePlan>,
    /// Redacted errors that prevent apply.
    pub blockers: Vec<String>,
    /// Notices about missing selections and other degraded input.
    pub warnings: Vec<String>,
    /// Snapshot of the private state file used to plan ownership changes.
    pub state_snapshot: Option<Fingerprint>,
    /// Agent keys installed and selected for this project.
    pub eligible_targets: BTreeSet<&'static str>,
}

impl Plan {
    /// Whether applying the plan could change an agent's MCP config or metadata.
    #[must_use]
    pub fn has_changes(&self) -> bool {
        self.files
            .iter()
            .any(|file| file.pending || !file.actions.is_empty())
    }

    /// Whether a server has a pending deployment action or a reported conflict.
    #[must_use]
    pub fn is_drifted(&self, id: &str) -> bool {
        self.files.iter().any(|file| {
            file.actions.iter().any(|action| action.server == id)
                || file
                    .statuses
                    .get(id)
                    .is_some_and(|status| *status != DeploymentStatus::InSync)
        })
    }

    /// Collects edit-loss conditions awaiting approval in the current invocation.
    #[must_use]
    pub fn confirmable_blockers(&self) -> Vec<ConfirmableBlocker> {
        self.files
            .iter()
            .flat_map(|file| {
                file.actions
                    .iter()
                    .filter(|action| action.confirm && !action.transition.approved)
                    .map(|action| {
                        let fields = if action.discarded_fields.is_empty() {
                            String::new()
                        } else {
                            format!(
                                " (also removes fields {})",
                                action.discarded_fields.join(", ")
                            )
                        };
                        ConfirmableBlocker::McpEdit {
                            server: action.server.clone(),
                            agent: file.agent,
                            action: action.kind,
                            transition: action.transition.clone(),
                            fields,
                        }
                    })
            })
            .collect()
    }
}

/// Reads only project MCP inputs and builds a plan against the supplied selection manifest.
#[must_use]
pub fn plan(
    root: &Path,
    registry_path: &Path,
    manifest: &Manifest,
    catalog: &Registry,
    protected: &[PathBuf],
) -> Plan {
    let state = State::read_snapshot(root, protected);
    let registry = registry::RegistryLoad::read(registry_path);
    plan_scoped_from(
        PlanContext {
            registry_path,
            load: &registry,
            manifest,
            scope: None,
            catalog,
        },
        state,
        AgentAdapter::mcp_capabilities,
        |adapter| adapter.inspect_mcp(root, protected),
    )
}

type InspectedAgent = (Option<Fingerprint>, BTreeMap<String, McpEntry>);

/// Native inputs captured when the project opens or refreshes.
pub(crate) struct Snapshot {
    pub registry: registry::RegistryLoad,
    state: (State, Option<Fingerprint>),
    agents: BTreeMap<&'static str, Result<InspectedAgent, String>>,
}

impl Snapshot {
    pub fn load(
        root: &Path,
        registry: registry::RegistryLoad,
        catalog: &Registry,
        protected: &[PathBuf],
    ) -> Result<Self> {
        let state = State::read_snapshot(root, protected)?;
        let agents = agent::mcp_agents()
            .filter(|adapter| {
                let key = adapter.key();
                state.0.owned.contains_key(key)
                    || state.0.pending.contains_key(key)
                    || catalog.installed_agents.contains(key)
            })
            .map(|adapter| {
                (
                    adapter.key(),
                    adapter
                        .inspect_mcp(root, protected)
                        .map_err(|error| format!("{error:#}")),
                )
            })
            .collect();
        Ok(Self {
            registry,
            state,
            agents,
        })
    }

    pub fn plan(&self, path: &Path, manifest: &Manifest, catalog: &Registry) -> Plan {
        self.plan_scoped(path, manifest, catalog, None)
    }

    pub(crate) fn cleanup_scope(&self, manifest: &Manifest) -> BTreeSet<String> {
        let Some(registry) = self.registry.registry() else {
            return BTreeSet::new();
        };
        let selection = manifest.mcp_selection(registry);
        let enabled_keys: BTreeSet<&str> = selection
            .enabled_servers
            .iter()
            .map(|id| registry.server_key(id))
            .collect();
        self.state
            .0
            .owned
            .values()
            .flat_map(|owned| owned.keys())
            .chain(
                self.state
                    .0
                    .pending
                    .values()
                    .flat_map(|pending| pending.entries.keys()),
            )
            .filter(|entry_key| !enabled_keys.contains(entry_key.as_str()))
            .cloned()
            .collect()
    }

    pub(crate) fn plan_scoped(
        &self,
        path: &Path,
        manifest: &Manifest,
        catalog: &Registry,
        servers: Option<&BTreeSet<String>>,
    ) -> Plan {
        plan_scoped_from(
            PlanContext {
                registry_path: path,
                load: &self.registry,
                manifest,
                scope: servers,
                catalog,
            },
            Ok(self.state.clone()),
            AgentAdapter::mcp_capabilities,
            |adapter| {
                self.agents
                    .get(adapter.key())
                    .cloned()
                    .unwrap_or_else(|| {
                        Err("Target eligibility changed. Refresh the project.".into())
                    })
                    .map_err(|reason| anyhow!("MCP apply stopped: {reason}"))
            },
        )
    }
}

struct PlanContext<'a> {
    registry_path: &'a Path,
    load: &'a registry::RegistryLoad,
    manifest: &'a Manifest,
    scope: Option<&'a BTreeSet<String>>,
    catalog: &'a Registry,
}

fn plan_scoped_from(
    ctx: PlanContext<'_>,
    state: Result<(State, Option<Fingerprint>)>,
    capabilities: impl Fn(&'static dyn AgentAdapter) -> Capabilities,
    inspect: impl Fn(&'static dyn AgentAdapter) -> Result<InspectedAgent>,
) -> Plan {
    let PlanContext {
        registry_path,
        load,
        manifest,
        scope,
        catalog,
    } = ctx;
    let supported: BTreeSet<String> = agent::mcp_agents()
        .map(|adapter| adapter.key().to_owned())
        .collect();
    let eligible = eligible_agents(&manifest.agents, &catalog.installed_agents, &supported);
    let mut plan = Plan {
        eligible_targets: agent::mcp_agents()
            .map(AgentAdapter::key)
            .filter(|key| eligible.contains(key))
            .collect(),
        ..Plan::default()
    };
    let (state, snapshot) = match state {
        Ok(state) => state,
        Err(error) => {
            plan.blockers.push(format!("{error:#}"));
            return plan;
        }
    };
    plan.state_snapshot = snapshot;
    let needs_registry = scope.is_some()
        || manifest.mcps.has_enabled()
        || state.owned.values().any(|owned| !owned.is_empty())
        || !state.pending.is_empty();
    let empty = Registry::default();
    let registry = match load {
        registry::RegistryLoad::Loaded(registry) => registry.as_ref(),
        registry::RegistryLoad::Absent if !needs_registry => &empty,
        registry::RegistryLoad::Absent => {
            plan.blockers.push(format!(
                "required MCP registry is missing at '{}'",
                registry_path.display()
            ));
            return plan;
        }
        registry::RegistryLoad::Failed(error) if !needs_registry => {
            plan.warnings.push(error.to_string());
            &empty
        }
        registry::RegistryLoad::Failed(error) => {
            plan.blockers.push(error.to_string());
            return plan;
        }
    };
    let server_ids: BTreeSet<String> = registry.mcp_servers.keys().cloned().collect();
    let selection = manifest.mcp_selection(registry);
    plan.warnings.extend(
        selection
            .missing_presets
            .iter()
            .map(|id| format!("missing preset '{id}'")),
    );
    plan.warnings.extend(
        selection
            .missing_servers
            .iter()
            .map(|id| format!("missing MCP server '{id}'")),
    );
    let scope_keys: Option<BTreeSet<String>> = scope.map(|scope| {
        scope
            .iter()
            .map(|id| registry.server_key(id).to_owned())
            .collect()
    });
    let desired: BTreeMap<String, &McpServer> = selection
        .enabled_servers
        .intersection(&server_ids)
        .filter_map(|id| {
            let server = registry.mcp_servers.get(id)?;
            let entry_key = server.name.trim().to_owned();
            scope_keys
                .as_ref()
                .is_none_or(|scope| scope.contains(&entry_key))
                .then_some((entry_key, server))
        })
        .collect();
    let selected_keys: BTreeSet<String> = selection
        .enabled_servers
        .iter()
        .map(|id| registry.server_key(id).to_owned())
        .collect();
    let disabled_keys: BTreeSet<String> = selection
        .disabled_servers
        .iter()
        .map(|id| registry.server_key(id).to_owned())
        .collect();
    for adapter in agent::mcp_agents() {
        let key = adapter.key();
        let wants = plan.eligible_targets.contains(key);
        let pending = state.pending.get(key);
        let mut owned = state.owned.get(key).cloned().unwrap_or_default();
        if let Some(scope) = &scope_keys {
            owned.retain(|entry_key, _| scope.contains(entry_key));
            if pending.is_some_and(|p| p.entries.keys().any(|entry_key| !scope.contains(entry_key)))
            {
                plan.blockers.push(format!(
                    "Pending MCP work for another server in {}. Run agent-env sync to recover it.",
                    adapter.display_name()
                ));
                continue;
            }
        }
        let has_pending = pending.is_some_and(|p| {
            scope_keys
                .as_ref()
                .is_none_or(|scope| p.entries.keys().any(|entry_key| scope.contains(entry_key)))
        });
        if owned.is_empty() && !has_pending && (!wants || desired.is_empty()) {
            continue;
        }
        let inputs = AgentPlanInputs {
            adapter,
            capabilities: capabilities(adapter),
            wants,
            owned,
            pending,
            desired: &desired,
            selected: &selected_keys,
            unresolved_preset: !selection.missing_presets.is_empty(),
            has_missing_server: selection
                .enabled_servers
                .iter()
                .any(|id| !server_ids.contains(id)),
            disabled: &disabled_keys,
        };
        match inspect(adapter)
            .and_then(|inspected| plan_agent(inputs, inspected, &mut plan.blockers))
        {
            Ok(file) => plan.files.push(file),
            Err(error) => plan.blockers.push(format!("{error:#}")),
        }
    }
    plan
}

struct AgentPlanInputs<'a> {
    adapter: &'static dyn AgentAdapter,
    capabilities: Capabilities,
    wants: bool,
    owned: BTreeMap<String, Fingerprint>,
    pending: Option<&'a PendingFile>,
    desired: &'a BTreeMap<String, &'a McpServer>,
    selected: &'a BTreeSet<String>,
    unresolved_preset: bool,
    has_missing_server: bool,
    disabled: &'a BTreeSet<String>,
}

struct PlannedEntry {
    kind: ActionKind,
    after: EntryState,
    ownership: Ownership,
    confirm: bool,
    discarded_fields: Vec<String>,
}

fn replay_pending_recovery(
    adapter: &'static dyn AgentAdapter,
    pending: &PendingFile,
    entries: &BTreeMap<String, McpEntry>,
    owned: &mut BTreeMap<String, Fingerprint>,
    file: &mut FilePlan,
    blockers: &mut Vec<String>,
) {
    for (id, transition) in &pending.entries {
        match transition.classify(entry_state(entries.get(id))) {
            Recovery::Completed(ownership) => {
                match ownership {
                    Ownership::Managed(fingerprint) => {
                        owned.insert(id.clone(), fingerprint);
                    }
                    Ownership::Removed => {
                        owned.remove(id);
                    }
                }
                file.actions.push(Action {
                    server: id.clone(),
                    kind: ActionKind::Recover,
                    transition: transition.clone(),
                    confirm: false,
                    discarded_fields: Vec::new(),
                });
            }
            Recovery::Pending => (),
            Recovery::Conflict => {
                let key = adapter.key();
                let reason = format!(
                    "conflicted interrupted write. To keep the native entry, review ownership with agent-env relinquish {key} {id}"
                );
                blockers.push(entry_error(adapter, id, &reason));
                file.statuses
                    .insert(id.clone(), DeploymentStatus::RecoveryConflict);
            }
        }
    }
}

fn plan_desired_server(
    inputs: &AgentPlanInputs<'_>,
    id: &str,
    live: Option<&McpEntry>,
    baseline: Option<Fingerprint>,
    edited: bool,
    file: &mut FilePlan,
    blockers: &mut Vec<String>,
) -> Option<PlannedEntry> {
    let adapter = inputs.adapter;
    let server = inputs.desired[id];
    let desired =
        match adapter.preview_mcp_server_with_capabilities(id, server, inputs.capabilities) {
            RenderOutcome::Rendered(entry) => entry,
            RenderOutcome::Unsupported(reason) => {
                blockers.push(entry_error(adapter, id, reason));
                file.statuses
                    .insert(id.to_owned(), DeploymentStatus::UnsupportedMapping);
                return None;
            }
        };
    let before = entry_state(live);
    let fingerprint = desired.connection;
    let ownership = Ownership::Managed(fingerprint);
    if baseline.is_none() && live.is_some() {
        if live.is_some_and(|l| l.full == desired.full) {
            return Some(PlannedEntry {
                kind: ActionKind::Adopt,
                after: before,
                ownership,
                confirm: false,
                discarded_fields: Vec::new(),
            });
        }
        blockers.push(entry_error(adapter, id, "unmanaged entry does not match"));
        file.statuses
            .insert(id.to_owned(), DeploymentStatus::UnmanagedConflict);
        return None;
    }
    if live.map(|e| e.connection) == Some(fingerprint) {
        if edited {
            return Some(PlannedEntry {
                kind: ActionKind::Adopt,
                after: before,
                ownership,
                confirm: true,
                discarded_fields: Vec::new(),
            });
        }
        file.statuses
            .insert(id.to_owned(), DeploymentStatus::InSync);
        return None;
    }
    let after = EntryState::Present(desired.full);
    if before == after {
        return Some(PlannedEntry {
            kind: ActionKind::Adopt,
            after,
            ownership,
            confirm: edited,
            discarded_fields: Vec::new(),
        });
    }
    file.changes.insert(id.to_owned(), Some(server.clone()));
    let kind = if live.is_some() {
        ActionKind::Update
    } else {
        ActionKind::Create
    };
    Some(PlannedEntry {
        kind,
        after,
        ownership,
        confirm: edited,
        discarded_fields: Vec::new(),
    })
}

fn plan_removed_server(
    inputs: &AgentPlanInputs<'_>,
    id: &str,
    live: Option<&McpEntry>,
    edited: bool,
    file: &mut FilePlan,
    blockers: &mut Vec<String>,
) -> Option<PlannedEntry> {
    if inputs.wants
        && !inputs.disabled.contains(id)
        && (inputs.selected.contains(id) || inputs.unresolved_preset || inputs.has_missing_server)
    {
        let status = if inputs.selected.contains(id) || inputs.has_missing_server {
            DeploymentStatus::MissingDefinition
        } else {
            DeploymentStatus::UnresolvedPreset
        };
        file.statuses.insert(id.to_owned(), status);
        return None;
    }
    if !inputs.capabilities.removal {
        blockers.push(entry_error(
            inputs.adapter,
            id,
            "MCP removal is unverified on this platform",
        ));
        file.statuses
            .insert(id.to_owned(), DeploymentStatus::UnsupportedMapping);
        return None;
    }
    let (kind, confirm, discarded_fields) = if let Some(entry) = live {
        let fields = entry.unrelated_keys.clone();
        file.changes.insert(id.to_owned(), None);
        (ActionKind::Remove, edited || !fields.is_empty(), fields)
    } else {
        (ActionKind::Forget, false, Vec::new())
    };
    Some(PlannedEntry {
        kind,
        after: EntryState::Absent,
        ownership: Ownership::Removed,
        confirm,
        discarded_fields,
    })
}

fn plan_agent(
    inputs: AgentPlanInputs<'_>,
    (snapshot, entries): InspectedAgent,
    blockers: &mut Vec<String>,
) -> Result<FilePlan> {
    let adapter = inputs.adapter;
    if inputs.pending.is_some() {
        inputs.capabilities.require_recovery(adapter)?;
    }
    let mut file = FilePlan {
        agent: adapter.key(),
        snapshot,
        pending: inputs.pending.is_some(),
        actions: Vec::new(),
        statuses: BTreeMap::new(),
        changes: BTreeMap::new(),
    };
    let mut owned = inputs.owned.clone();
    if let Some(pending) = inputs.pending {
        replay_pending_recovery(adapter, pending, &entries, &mut owned, &mut file, blockers);
    }

    let mut ids: BTreeSet<_> = owned.keys().cloned().collect();
    if inputs.wants {
        ids.extend(inputs.desired.keys().cloned());
    }
    for id in ids {
        if file.statuses.contains_key(&id) {
            continue;
        }
        let live = entries.get(&id);
        let before = entry_state(live);
        let baseline = owned.get(&id).copied();
        let edited = baseline.is_some() && live.map(|e| e.connection) != baseline;
        let planned = if inputs.wants && inputs.desired.contains_key(&id) {
            plan_desired_server(&inputs, &id, live, baseline, edited, &mut file, blockers)
        } else {
            plan_removed_server(&inputs, &id, live, edited, &mut file, blockers)
        };
        let Some(planned) = planned else {
            continue;
        };
        let mut transition = Transition {
            before,
            after: planned.after,
            ownership: planned.ownership,
            approved: false,
        };
        transition.approved = inputs
            .pending
            .and_then(|pending| pending.entries.get(&id))
            .is_some_and(|previous| previous.approves(&transition, before));
        file.actions.push(Action {
            server: id,
            kind: planned.kind,
            transition,
            confirm: planned.confirm,
            discarded_fields: planned.discarded_fields,
        });
    }
    Ok(file)
}

fn entry_state(entry: Option<&McpEntry>) -> EntryState {
    match entry {
        Some(entry) => EntryState::Present(entry.full),
        None => EntryState::Absent,
    }
}

fn entry_error(adapter: &dyn AgentAdapter, id: &str, message: &str) -> String {
    format!("MCP server '{id}' for {}: {message}", adapter.key())
}

#[cfg(test)]
mod capability_tests {
    use super::*;
    use crate::agent::mcp_capabilities::Mapping;

    #[test]
    fn one_target_can_render_stdio_and_block_unverified_bearer() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("agent-env");
        std::fs::create_dir_all(registry::mcps_dir(&dir)).unwrap();
        std::fs::write(
            registry::server_path(&dir, "local"),
            r#"
version = 1
transport = "stdio"
command = "fixture"
"#,
        )
        .unwrap();
        std::fs::write(
            registry::server_path(&dir, "remote"),
            r#"
version = 1
transport = "http"
url = "http://127.0.0.1:3000"
bearer_token_env_var = "FIXTURE_TOKEN"
"#,
        )
        .unwrap();
        let registry = registry::RegistryLoad::read(&dir);
        let catalog = Registry {
            installed_agents: ["codex".into()].into(),
            ..Registry::default()
        };

        for (selected, creates, blocks) in [
            (&["local"][..], true, false),
            (&["remote"][..], false, true),
            (&["local", "remote"][..], true, true),
        ] {
            let mut manifest = Manifest::default();
            for id in selected {
                manifest.mcps.enable(*id);
            }
            let result = plan_scoped_from(
                PlanContext {
                    registry_path: &dir,
                    load: &registry,
                    manifest: &manifest,
                    scope: None,
                    catalog: &catalog,
                },
                Ok((State::default(), None)),
                |_| Capabilities {
                    mappings: &[Mapping::Stdio],
                    removal: false,
                    recovery: false,
                },
                |_| Ok((None, BTreeMap::new())),
            );
            let file = &result.files[0];
            assert_eq!(!file.changes.is_empty(), creates);
            assert_eq!(!result.blockers.is_empty(), blocks);
            assert_eq!(
                file.statuses.get("remote"),
                blocks.then_some(&DeploymentStatus::UnsupportedMapping)
            );
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn renamed_server_updates_native_configs_and_ownership_atomically() {
        use crate::fs_ops::{LockOutcome, ProjectLock};
        use crate::project::mcp::exec::{Approval, apply_locked};

        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let reg_dir = tmp.path().join("agent-env");
        let write_reg = |name: &str| {
            let mcps = registry::mcps_dir(&reg_dir);
            if mcps.exists() {
                std::fs::remove_dir_all(&mcps).unwrap();
            }
            std::fs::create_dir_all(&mcps).unwrap();
            std::fs::write(
                registry::presets_path(&reg_dir),
                format!("version = 1\n[presets.Core]\nmcps = [\"{name}\"]\n"),
            )
            .unwrap();
            std::fs::write(
                registry::server_path(&reg_dir, name),
                "version = 1\ntransport = \"stdio\"\ncommand = \"mail-server\"\n",
            )
            .unwrap();
        };
        write_reg("agent-mail");

        let catalog = Registry {
            installed_agents: ["codex".into(), "claude_code".into()].into(),
            ..Registry::default()
        };
        let mut manifest = Manifest::default();
        manifest.presets.enable("Core");

        let lock = match ProjectLock::try_acquire(&project, &[]).unwrap() {
            LockOutcome::Acquired(lock) => lock,
            LockOutcome::Blocked(b) => panic!("unexpected lock blocker: {b}"),
        };

        let initial = plan(&project, &reg_dir, &manifest, &catalog, &[]);
        assert!(initial.blockers.is_empty(), "{:?}", initial.blockers);
        assert!(
            apply_locked(&project, &[], &initial, Approval::None, &lock)
                .failure
                .is_none()
        );

        let codex = std::fs::read_to_string(project.join(".codex/config.toml")).unwrap();
        let claude = std::fs::read_to_string(project.join(".mcp.json")).unwrap();
        assert!(codex.contains("[mcp_servers.agent-mail]"), "{codex}");
        assert!(claude.contains("\"agent-mail\""), "{claude}");
        let state = State::load(&project, &[]).unwrap();
        assert!(state.owned["codex"].contains_key("agent-mail"));

        // Rename server in registry -> next sync atomically removes old entry and writes new one.
        write_reg("mail-hub");
        let rename = plan(&project, &reg_dir, &manifest, &catalog, &[]);
        assert!(rename.blockers.is_empty(), "{:?}", rename.blockers);
        for file in &rename.files {
            assert!(
                file.actions
                    .iter()
                    .any(|a| a.server == "agent-mail" && a.kind == ActionKind::Remove)
            );
            assert!(
                file.actions
                    .iter()
                    .any(|a| a.server == "mail-hub" && a.kind == ActionKind::Create)
            );
        }
        assert!(
            apply_locked(&project, &[], &rename, Approval::None, &lock)
                .failure
                .is_none()
        );

        let codex = std::fs::read_to_string(project.join(".codex/config.toml")).unwrap();
        let claude = std::fs::read_to_string(project.join(".mcp.json")).unwrap();
        assert!(codex.contains("[mcp_servers.mail-hub]"), "{codex}");
        assert!(!codex.contains("agent-mail"), "{codex}");
        assert!(claude.contains("\"mail-hub\""), "{claude}");
        assert!(!claude.contains("agent-mail"), "{claude}");
        let state = State::load(&project, &[]).unwrap();
        assert!(state.owned["codex"].contains_key("mail-hub"));
        assert!(!state.owned["codex"].contains_key("agent-mail"));
    }
}
