//! Durable, per-agent MCP execution. Callers share the project lock with the skill executor.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};

use crate::agent::{self, AgentAdapter};
use crate::fs_ops::{ProjectLock, canonicalize_project_root};

use super::journal::{Ownership, PendingFile, STATE_PATH, State};
use super::plan::{Action, ActionKind, FilePlan, Plan};

/// Outcome of applying the MCP portion of a preflighted project plan.
#[derive(Debug, Default)]
pub struct Outcome {
    /// All actions in agents whose ownership state was finalized.
    pub completed: Vec<(&'static str, Action)>,
    /// Actions still pending on disk or awaiting checked recovery.
    pub pending: Vec<(&'static str, Action)>,
    /// Redacted planning notices to carry through apply.
    pub warnings: Vec<String>,
    /// Earlier staging records whose identity could not be verified for removal.
    pub abandoned: Vec<PathBuf>,
    /// Error that stopped the remaining actions, if any.
    pub failure: Option<anyhow::Error>,
}

/// Approval of the current plan obtained from the CLI or TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approval {
    /// Only unguarded or exactly journal-approved actions may proceed.
    None,
    /// The caller has approved the confirmable actions in this exact plan.
    Confirmed,
}

/// File boundaries for deterministic interruption and concurrency tests.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultPoint {
    BeforeFile,
    BeforeStagingIdentity,
    BeforeRename,
    AfterRename,
    BeforeFinalize,
}

/// Executes a scoped plan already refreshed while holding the shared project lock.
///
/// The caller must hold the lock from revalidation through execution. Manifest writes
/// must be durable before calling this function. All project snapshots are checked
/// before the first native change, then each agent is rechecked just before replacement.
#[must_use]
pub fn apply_locked(
    root: &Path,
    protected: &[PathBuf],
    plan: &Plan,
    approval: Approval,
    lock: &ProjectLock,
) -> Outcome {
    apply_locked_with_hook(root, protected, plan, approval, lock, |_, _| Ok(()))
}

/// Executes a locked plan with deterministic interruption hooks.
#[doc(hidden)]
#[must_use]
pub fn apply_locked_with_hook(
    root: &Path,
    protected: &[PathBuf],
    plan: &Plan,
    approval: Approval,
    lock: &ProjectLock,
    mut hook: impl FnMut(FaultPoint, &'static str) -> Result<()>,
) -> Outcome {
    let mut output = Outcome {
        warnings: plan.warnings.clone(),
        pending: plan
            .files
            .iter()
            .flat_map(|file| {
                file.actions
                    .iter()
                    .cloned()
                    .map(|action| (file.agent, action))
            })
            .collect(),
        ..Outcome::default()
    };
    if let Err(error) = apply_files(
        root,
        protected,
        plan,
        approval,
        lock,
        &mut output,
        &mut hook,
    ) {
        output.failure = Some(error);
    }
    output
}

fn apply_files(
    root: &Path,
    protected: &[PathBuf],
    plan: &Plan,
    approval: Approval,
    lock: &ProjectLock,
    output: &mut Outcome,
    hook: &mut impl FnMut(FaultPoint, &'static str) -> Result<()>,
) -> Result<()> {
    let canonical_root = canonicalize_project_root(root)?;
    if lock.path() != canonical_root.join(ProjectLock::REL_PATH) {
        bail!(
            "invalid project root '{}': project lock belongs to another project",
            canonical_root.display()
        );
    }
    if !plan.blockers.is_empty() {
        bail!("MCP apply stopped: {}", plan.blockers.join("\n"));
    }
    if approval == Approval::None
        && plan
            .files
            .iter()
            .flat_map(|file| &file.actions)
            .any(|action| action.confirm && !action.transition.approved)
    {
        bail!("MCP apply stopped: confirmation required for MCP actions");
    }
    for file in &plan.files {
        let adapter = adapter_for(file.agent)?;
        check_snapshot(root, adapter, file, protected)?;
    }
    if !plan.has_changes() {
        return crate::project_state::recover(lock, protected);
    }
    let (mut state, snapshot) = State::read_snapshot(root, protected)?;
    if snapshot != plan.state_snapshot {
        bail!("project state changed on disk since planning ('{STATE_PATH}'); re-run to refresh");
    }
    for file in &plan.files {
        let adapter = adapter_for(file.agent)?;
        let capabilities = adapter.mcp_capabilities();
        if state.pending.contains_key(file.agent) {
            capabilities.require_recovery(adapter)?;
        }
        if !capabilities.removal
            && file
                .actions
                .iter()
                .any(|action| matches!(action.kind, ActionKind::Remove | ActionKind::Forget))
        {
            bail!(
                "MCP apply stopped: MCP removal for {} is unverified on this platform",
                adapter.key()
            );
        }
    }
    crate::project_state::recover(lock, protected)?;
    for file in &plan.files {
        if !file.pending && file.actions.is_empty() {
            continue;
        }
        hook(FaultPoint::BeforeFile, file.agent)?;
        apply_agent(protected, file, approval, lock, &mut state, output, hook)?;
        output.completed.extend(
            file.actions
                .iter()
                .cloned()
                .map(|action| (file.agent, action)),
        );
        output.pending.retain(|(agent, _)| *agent != file.agent);
    }
    Ok(())
}

fn apply_agent(
    protected: &[PathBuf],
    file: &FilePlan,
    approval: Approval,
    lock: &ProjectLock,
    state: &mut State,
    output: &mut Outcome,
    hook: &mut impl FnMut(FaultPoint, &'static str) -> Result<()>,
) -> Result<()> {
    let root = lock.project_root();
    let adapter = adapter_for(file.agent)?;
    check_snapshot(root, adapter, file, protected)?;
    if let Some(staging) = state
        .pending
        .get(file.agent)
        .and_then(|pending| pending.staging.as_ref())
    {
        adapter.cleanup_mcp_staging(root, protected, staging, &mut output.abandoned)?;
    }
    for action in file
        .actions
        .iter()
        .filter(|action| action.kind == ActionKind::Recover)
    {
        record_ownership(state, file.agent, action);
    }

    if !file.changes.is_empty() {
        let mut entries = BTreeMap::new();
        for action in &file.actions {
            if action.kind != ActionKind::Recover
                && action.transition.before != action.transition.after
            {
                let mut transition = action.transition.clone();
                transition.approved |= action.confirm && approval == Approval::Confirmed;
                entries.insert(action.server.clone(), transition);
            }
        }
        let changes: Vec<(&str, Option<&super::registry::Server>)> = file
            .changes
            .iter()
            .map(|(id, server)| (id.as_str(), server.as_ref()))
            .collect();
        let agent_key = file.agent;
        let mut on_staged = |staging| {
            state.pending.insert(
                agent_key.to_owned(),
                PendingFile {
                    entries: entries.clone(),
                    staging: Some(staging),
                },
            );
            state.save(lock, protected)
        };
        let mut on_fault = |point| hook(point, agent_key);
        adapter.apply_mcp_changes_with_hook(
            root,
            protected,
            file.snapshot,
            &changes,
            &mut on_staged,
            &mut on_fault,
        )?;
    }

    hook(FaultPoint::BeforeFinalize, file.agent)?;
    for action in &file.actions {
        record_ownership(state, file.agent, action);
    }
    state.pending.remove(file.agent);
    state.save(lock, protected)
}

fn adapter_for(key: &str) -> Result<&'static dyn AgentAdapter> {
    agent::find(key)
        .filter(|a| a.supports_mcp())
        .ok_or_else(|| anyhow!("unknown MCP target agent '{key}'"))
}

fn check_snapshot(
    root: &Path,
    adapter: &dyn AgentAdapter,
    file: &FilePlan,
    protected: &[PathBuf],
) -> Result<()> {
    let (live_snapshot, _) = adapter.inspect_mcp(root, protected)?;
    if live_snapshot != file.snapshot {
        bail!(
            "project state changed on disk since planning ('{}'); re-run to refresh",
            adapter.display_name()
        );
    }
    Ok(())
}

fn record_ownership(state: &mut State, agent: &str, action: &Action) {
    match action.transition.ownership {
        Ownership::Managed(hash) => {
            state
                .owned
                .entry(agent.to_owned())
                .or_default()
                .insert(action.server.clone(), hash);
        }
        Ownership::Removed => {
            if let Some(owned) = state.owned.get_mut(agent) {
                owned.remove(&action.server);
                if owned.is_empty() {
                    state.owned.remove(agent);
                }
            }
        }
    }
}

pub(crate) fn sync_directory(path: &Path) -> Result<()> {
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|error| {
            anyhow::Error::new(error).context(format!("syncing directory '{}'", path.display()))
        })
}
