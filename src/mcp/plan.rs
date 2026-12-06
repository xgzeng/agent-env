//! Read-only planning of native file edits, ownership changes, and recovery.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use crate::config::Manifest;
use crate::error::{AppError, ConfirmableBlocker};
use crate::skills_manager::Catalog;

use super::adapters::{NativeConfig, NativeEntry, render_with_capabilities};
use super::capabilities::Capabilities;
use super::journal::{
    EntryState, Fingerprint, Ownership, PendingFile, Recovery, State, Transition,
};
use super::paths::{Target, read_project_file};
use super::registry::{self, Registry};
use super::{eligible_agents, resolve_selection};

/// Native file or ownership action shown to users during preview and review.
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
    /// Stable registry key used verbatim for the native entry.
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

/// One source snapshot and the combined operation for a native file.
#[derive(Clone, PartialEq, Eq)]
pub struct FilePlan {
    /// Native destination, including its corresponding agent key.
    pub target: Target,
    /// Complete source byte fingerprint, or absence.
    pub snapshot: Option<Fingerprint>,
    /// Whether a prior write or staging record still needs processing.
    pub pending: bool,
    /// All native and ownership actions for this file.
    pub actions: Vec<Action>,
    /// Current state of entries with no executable action.
    pub statuses: BTreeMap<String, DeploymentStatus>,
    /// Full replacement bytes, if there is a native change.
    pub replacement: Option<Vec<u8>>,
}

impl fmt::Debug for FilePlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilePlan")
            .field("target", &self.target)
            .field("snapshot", &self.snapshot)
            .field("pending", &self.pending)
            .field("actions", &self.actions)
            .field("statuses", &self.statuses)
            .finish_non_exhaustive()
    }
}

/// Read-only deployment status for a server with no executable action for a target.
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
    /// File plans in stable target order.
    pub files: Vec<FilePlan>,
    /// Redacted errors that prevent apply.
    pub blockers: Vec<String>,
    /// Notices about missing selections and other degraded input.
    pub warnings: Vec<String>,
    /// Snapshot of the private state file used to plan ownership changes.
    pub state_snapshot: Option<Fingerprint>,
    /// Targets installed, globally enabled, and selected for this project.
    pub eligible_targets: BTreeSet<Target>,
}

impl Plan {
    /// Whether applying the plan could change a native file or MCP metadata.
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
                            path: PathBuf::from(file.target.relative_path()),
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
    catalog: &Catalog,
    protected: &[PathBuf],
) -> Plan {
    let state = State::read_snapshot(root, protected);
    let registry = registry::RegistryLoad::read(registry_path);
    plan_from(
        registry_path,
        &registry,
        state,
        manifest,
        catalog,
        Capabilities::for_target,
        |target| read_native(root, target, protected),
    )
}

/// Native inputs frozen for the lifetime of an interactive draft.
pub(crate) struct Snapshot {
    pub registry: registry::RegistryLoad,
    state: (State, Option<Fingerprint>),
    files: BTreeMap<Target, Result<Option<Vec<u8>>, String>>,
}

impl Snapshot {
    pub fn load(
        root: &Path,
        registry_path: &Path,
        catalog: &Catalog,
        protected: &[PathBuf],
    ) -> Result<Self, AppError> {
        let state = State::read_snapshot(root, protected)?;
        let files = Target::ALL
            .into_iter()
            .filter(|target| {
                state.0.owned.contains_key(target)
                    || state.0.pending.contains_key(target)
                    || catalog
                        .find_agent(target.agent_key())
                        .is_some_and(|agent| agent.enabled && super::agent_installed_for_mcp(agent))
            })
            .map(|target| {
                (
                    target,
                    read_native(root, target, protected).map_err(|error| error.to_string()),
                )
            })
            .collect();
        Ok(Self {
            registry: registry::RegistryLoad::read(registry_path),
            state,
            files,
        })
    }

    pub fn plan(&self, path: &Path, manifest: &Manifest, catalog: &Catalog) -> Plan {
        self.plan_scoped(path, manifest, catalog, None)
    }

    pub(crate) fn cleanup_scope(&self, manifest: &Manifest) -> BTreeSet<String> {
        let Some(registry) = self.registry.registry() else {
            return BTreeSet::new();
        };
        let selection = registry.selection(&manifest.mcp);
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
            .filter(|id| !selection.enabled_servers.contains(*id))
            .cloned()
            .collect()
    }

    pub(crate) fn plan_scoped(
        &self,
        path: &Path,
        manifest: &Manifest,
        catalog: &Catalog,
        servers: Option<&BTreeSet<String>>,
    ) -> Plan {
        plan_scoped_from(
            path,
            &self.registry,
            Ok(self.state.clone()),
            (manifest, servers),
            catalog,
            Capabilities::for_target,
            |target| {
                self.files
                    .get(&target)
                    .cloned()
                    .unwrap_or_else(|| {
                        Err("Target eligibility changed. Refresh the project.".into())
                    })
                    .map_err(|reason| AppError::McpApply { reason })
            },
        )
    }
}

fn plan_from(
    registry_path: &Path,
    load: &registry::RegistryLoad,
    state: Result<(State, Option<Fingerprint>), AppError>,
    manifest: &Manifest,
    catalog: &Catalog,
    capabilities: impl Fn(Target) -> Capabilities,
    read: impl Fn(Target) -> Result<Option<Vec<u8>>, AppError>,
) -> Plan {
    plan_scoped_from(
        registry_path,
        load,
        state,
        (manifest, None),
        catalog,
        capabilities,
        read,
    )
}

fn plan_scoped_from(
    registry_path: &Path,
    load: &registry::RegistryLoad,
    state: Result<(State, Option<Fingerprint>), AppError>,
    scope: (&Manifest, Option<&BTreeSet<String>>),
    catalog: &Catalog,
    capabilities: impl Fn(Target) -> Capabilities,
    read: impl Fn(Target) -> Result<Option<Vec<u8>>, AppError>,
) -> Plan {
    let (manifest, scope) = scope;
    let supported = Target::ALL
        .iter()
        .map(|target| target.agent_key().to_owned())
        .collect();
    let agents = eligible_agents(&manifest.agents, &catalog.agents, &supported);
    let mut plan = Plan {
        eligible_targets: Target::ALL
            .into_iter()
            .filter(|target| agents.contains(target.agent_key()))
            .collect(),
        ..Plan::default()
    };
    let (state, snapshot) = match state {
        Ok(state) => state,
        Err(error) => {
            plan.blockers.push(error.to_string());
            return plan;
        }
    };
    plan.state_snapshot = snapshot;
    let needs_registry = scope.is_some()
        || !manifest.mcp.presets.enabled.is_empty()
        || manifest
            .mcp
            .servers
            .enabled
            .iter()
            .any(|id| !manifest.mcp.servers.disabled.contains(id))
        || state.owned.values().any(|owned| !owned.is_empty())
        || !state.pending.is_empty();
    let empty = Registry::default();
    let registry = match load {
        registry::RegistryLoad::Loaded(registry) => registry,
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
    let server_ids = registry.servers.keys().cloned().collect();
    let presets = registry
        .presets
        .iter()
        .map(|(id, preset)| (id.clone(), preset.members.clone()))
        .collect();
    let selection = resolve_selection(&manifest.mcp, &presets, &server_ids);
    plan.warnings.extend(
        selection
            .missing_presets
            .iter()
            .map(|id| format!("missing MCP preset '{id}'")),
    );
    plan.warnings.extend(
        selection
            .missing_servers
            .iter()
            .map(|id| format!("missing MCP server '{id}'")),
    );
    let known_selected: BTreeSet<_> = selection
        .enabled_servers
        .intersection(&server_ids)
        .filter(|id| scope.is_none_or(|scope| scope.contains(*id)))
        .cloned()
        .collect();
    for target in Target::ALL {
        let wants = plan.eligible_targets.contains(&target);
        let pending = state.pending.get(&target);
        let mut owned = state.owned.get(&target).cloned().unwrap_or_default();
        if let Some(scope) = scope {
            owned.retain(|id, _| scope.contains(id));
            let pending_here =
                pending.is_some_and(|p| p.entries.keys().any(|id| scope.contains(id)));
            if owned.is_empty() && !pending_here && (!wants || known_selected.is_empty()) {
                continue;
            }
            if pending.is_some_and(|p| p.entries.keys().any(|id| !scope.contains(id))) {
                plan.blockers.push(format!(
                    "Pending MCP work for another server in '{}'. Run agent-env sync --mcp to recover it.",
                    target.relative_path()
                ));
                continue;
            }
        } else if owned.is_empty() && pending.is_none() && (!wants || known_selected.is_empty()) {
            continue;
        }
        let inputs = FileInputs {
            target,
            capabilities: capabilities(target),
            wants,
            owned,
            pending,
            registry,
            selected: &selection.enabled_servers,
            known_selected: &known_selected,
            unresolved_preset: !selection.missing_presets.is_empty(),
            disabled: &manifest.mcp.servers.disabled,
        };
        match read(target)
            .and_then(|source| plan_file(inputs, source.as_deref(), &mut plan.blockers))
        {
            Ok(file) => plan.files.push(file),
            Err(error) => plan.blockers.push(error.to_string()),
        }
    }
    plan
}

struct FileInputs<'a> {
    target: Target,
    capabilities: Capabilities,
    wants: bool,
    owned: BTreeMap<String, Fingerprint>,
    pending: Option<&'a PendingFile>,
    registry: &'a Registry,
    selected: &'a BTreeSet<String>,
    known_selected: &'a BTreeSet<String>,
    unresolved_preset: bool,
    disabled: &'a [String],
}

fn plan_file(
    inputs: FileInputs<'_>,
    source: Option<&[u8]>,
    blockers: &mut Vec<String>,
) -> Result<FilePlan, AppError> {
    let target = inputs.target;
    if inputs.pending.is_some() {
        inputs.capabilities.require_recovery(target)?;
    }
    let mut document = NativeConfig::parse(target, source)?;
    let entries = document.entries()?;
    let mut file = FilePlan {
        target,
        snapshot: source.map(Fingerprint::from_bytes),
        pending: inputs.pending.is_some(),
        actions: Vec::new(),
        statuses: BTreeMap::new(),
        replacement: None,
    };
    let mut owned = inputs.owned;
    if let Some(pending) = inputs.pending {
        for (id, transition) in &pending.entries {
            match transition.classify(entry_state(target, entries.get(id))?) {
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
                    let agent = target.agent_key();
                    let reason = format!(
                        "conflicted interrupted write. To keep the native entry, review ownership with agent-env relinquish {agent} {id}"
                    );
                    blockers.push(entry_error(target, id, &reason));
                    file.statuses
                        .insert(id.clone(), DeploymentStatus::RecoveryConflict);
                }
            }
        }
    }

    let mut ids: BTreeSet<_> = owned.keys().cloned().collect();
    if inputs.wants {
        ids.extend(inputs.known_selected.iter().cloned());
    }
    let mut file_changed = false;
    for id in ids {
        if file.statuses.contains_key(&id) {
            continue;
        }
        let live = entries.get(&id);
        let before = entry_state(target, live)?;
        let baseline = owned.get(&id).copied();
        let live_connection = live
            .map(|entry| entry.connection_fingerprint(target))
            .transpose()?;
        let edited = baseline.is_some() && live_connection != baseline;
        let (kind, after, ownership, confirm, discarded_fields) =
            if inputs.wants && inputs.known_selected.contains(&id) {
                let desired = match render_with_capabilities(
                    target,
                    &id,
                    &inputs.registry.servers[&id],
                    inputs.capabilities,
                ) {
                    Ok(entry) => entry,
                    Err(error) => {
                        blockers.push(entry_error(target, &id, &error.to_string()));
                        file.statuses
                            .insert(id, DeploymentStatus::UnsupportedMapping);
                        continue;
                    }
                };
                let fingerprint = desired.connection_fingerprint(target)?;
                let ownership = Ownership::Managed(fingerprint);
                if baseline.is_none() && live.is_some() {
                    if live == Some(&desired) {
                        (ActionKind::Adopt, before, ownership, false, Vec::new())
                    } else {
                        blockers.push(entry_error(target, &id, "unmanaged entry does not match"));
                        file.statuses
                            .insert(id, DeploymentStatus::UnmanagedConflict);
                        continue;
                    }
                } else if live_connection == Some(fingerprint) {
                    if edited {
                        (ActionKind::Adopt, before, ownership, true, Vec::new())
                    } else {
                        file.statuses.insert(id, DeploymentStatus::InSync);
                        continue;
                    }
                } else {
                    document.update(&id, &desired)?;
                    let after = entry_state(target, document.entries()?.get(&id))?;
                    if before == after {
                        (ActionKind::Adopt, after, ownership, edited, Vec::new())
                    } else {
                        file_changed = true;
                        let kind = if live.is_some() {
                            ActionKind::Update
                        } else {
                            ActionKind::Create
                        };
                        (kind, after, ownership, edited, Vec::new())
                    }
                }
            } else {
                if inputs.wants
                    && !inputs.disabled.contains(&id)
                    && (inputs.selected.contains(&id) || inputs.unresolved_preset)
                {
                    let status = if inputs.selected.contains(&id) {
                        DeploymentStatus::MissingDefinition
                    } else {
                        DeploymentStatus::UnresolvedPreset
                    };
                    file.statuses.insert(id, status);
                    continue;
                }
                if !inputs.capabilities.removal {
                    blockers.push(entry_error(
                        target,
                        &id,
                        "MCP removal is unverified on this platform",
                    ));
                    file.statuses
                        .insert(id, DeploymentStatus::UnsupportedMapping);
                    continue;
                }
                let (kind, confirm, discarded_fields) = if let Some(entry) = live {
                    let fields = entry.unrelated_keys(target);
                    document.remove(&id);
                    file_changed = true;
                    (ActionKind::Remove, edited || !fields.is_empty(), fields)
                } else {
                    (ActionKind::Forget, false, Vec::new())
                };
                (
                    kind,
                    EntryState::Absent,
                    Ownership::Removed,
                    confirm,
                    discarded_fields,
                )
            };
        let mut transition = Transition {
            before,
            after,
            ownership,
            approved: false,
        };
        transition.approved = inputs
            .pending
            .and_then(|pending| pending.entries.get(&id))
            .is_some_and(|previous| previous.approves(&transition, before));
        file.actions.push(Action {
            server: id,
            kind,
            transition,
            confirm,
            discarded_fields,
        });
    }
    if file_changed {
        file.replacement = Some(document.to_bytes()?);
    }
    Ok(file)
}

pub(crate) fn read_native(
    root: &Path,
    target: Target,
    protected: &[PathBuf],
) -> Result<Option<Vec<u8>>, AppError> {
    read_project_file(root, Path::new(target.relative_path()), protected)
}

fn entry_state(target: Target, entry: Option<&NativeEntry>) -> Result<EntryState, AppError> {
    match entry {
        Some(entry) => Ok(EntryState::Present(entry.fingerprint(target)?)),
        None => Ok(EntryState::Absent),
    }
}

fn entry_error(target: Target, id: &str, message: &str) -> String {
    format!(
        "MCP server '{id}' for {} at '{}': {message}",
        target.agent_key(),
        target.relative_path()
    )
}

#[cfg(test)]
mod capability_tests {
    use super::*;
    use crate::mcp::capabilities::Mapping;
    use crate::skills_manager::AgentInfo;

    #[test]
    fn one_target_can_render_stdio_and_block_unverified_bearer() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mcp.toml");
        std::fs::write(
            &path,
            r#"
version = 1
[servers.local.connection]
transport = "stdio"
command = "fixture"
[servers.remote.connection]
transport = "http"
url = "http://127.0.0.1:3000"
bearer_token_env_var = "FIXTURE_TOKEN"
"#,
        )
        .unwrap();
        let registry = registry::RegistryLoad::read(&path);
        let catalog = Catalog {
            agents: vec![AgentInfo {
                key: "codex".into(),
                display_name: "Codex".into(),
                installed: true,
                enabled: true,
                skills_dir: None,
                project_relative_skills_dir: None,
                is_custom: false,
                category: None,
            }],
            ..Catalog::default()
        };

        for (selected, creates, blocks) in [
            (&["local"][..], true, false),
            (&["remote"][..], false, true),
            (&["local", "remote"][..], true, true),
        ] {
            let mut manifest = Manifest::default();
            manifest.mcp.servers.enabled = selected.iter().map(|id| (*id).into()).collect();
            let result = plan_from(
                &path,
                &registry,
                Ok((State::default(), None)),
                &manifest,
                &catalog,
                |_| Capabilities {
                    mappings: &[Mapping::Stdio],
                    removal: false,
                    recovery: false,
                },
                |_| Ok(None),
            );
            let file = &result.files[0];
            assert_eq!(file.replacement.is_some(), creates);
            assert_eq!(!result.blockers.is_empty(), blocks);
            assert_eq!(
                file.statuses.get("remote"),
                blocks.then_some(&DeploymentStatus::UnsupportedMapping)
            );
        }
    }
}
