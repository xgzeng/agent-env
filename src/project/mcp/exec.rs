//! Durable, per-agent MCP execution. Callers share the project lock with the skill executor.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};

use crate::agent::{self, AgentAdapter};
use crate::fs_ops::{ProjectLock, canonicalize_project_root};

use super::journal::{OwnedEntry, State};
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
    /// Error that stopped the remaining actions, if any.
    pub failure: Option<anyhow::Error>,
}

/// Approval of the current plan obtained from the CLI or TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approval {
    /// Only unguarded actions may proceed.
    None,
    /// The caller has approved the confirmable actions in this exact plan.
    Confirmed,
}

/// File boundaries for deterministic interruption and concurrency tests.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultPoint {
    BeforeFile,
    AfterStageCreation,
    BeforeRename,
    AfterRename,
    BeforeFinalize,
}

/// Executes a plan already refreshed while holding the shared project lock.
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
            .any(|action| action.confirm)
    {
        bail!("MCP apply stopped: confirmation required for MCP actions");
    }
    for file in &plan.files {
        let adapter = adapter_for(file.agent)?;
        check_snapshot(root, adapter, file, protected)?;
    }
    for adapter in agent::mcp_agents().filter(|a| a.mcp_capabilities().recovery) {
        adapter.cleanup_mcp_staging(root, protected)?;
    }
    if !plan.has_changes() {
        return Ok(());
    }
    let mut state = State::load(root, protected)?;
    if state != plan.ownership {
        bail!("MCP ownership changed on disk. Review and retry");
    }
    for file in &plan.files {
        let adapter = adapter_for(file.agent)?;
        let capabilities = adapter.mcp_capabilities();
        if file.actions.iter().any(|a| a.kind == ActionKind::Recover) {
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

    for file in &plan.files {
        if file.actions.is_empty() {
            continue;
        }
        hook(FaultPoint::BeforeFile, file.agent)?;
        apply_agent(protected, file, lock, &mut state, hook)?;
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
    lock: &ProjectLock,
    state: &mut State,
    hook: &mut impl FnMut(FaultPoint, &'static str) -> Result<()>,
) -> Result<()> {
    let root = lock.project_root();
    let adapter = adapter_for(file.agent)?;
    check_snapshot(root, adapter, file, protected)?;
    for action in file
        .actions
        .iter()
        .filter(|action| action.kind == ActionKind::Recover)
    {
        record_ownership(state, file.agent, action);
    }

    if !file.changes.is_empty() {
        let owned = state.owned.entry(file.agent.into()).or_default();
        for action in &file.actions {
            if action.kind != ActionKind::Recover && file.changes.contains_key(&action.server) {
                owned.entry(action.server.clone()).or_default().pending = Some(action.write);
            }
        }
        state.save(lock, protected)?;
        let changes: Vec<(&str, Option<&crate::mcp::McpServer>)> = file
            .changes
            .iter()
            .map(|(id, server)| (id.as_str(), server.as_ref()))
            .collect();
        let agent_key = file.agent;
        let mut on_fault = |point| hook(point, agent_key);
        adapter.apply_mcp_changes_with_hook(
            root,
            protected,
            file.snapshot,
            &changes,
            &mut on_fault,
        )?;
    }

    hook(FaultPoint::BeforeFinalize, file.agent)?;
    for action in &file.actions {
        record_ownership(state, file.agent, action);
    }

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
    match action.write.after.fingerprint() {
        Some(hash) => {
            state.owned.entry(agent.to_owned()).or_default().insert(
                action.server.clone(),
                OwnedEntry {
                    deployed: Some(hash),
                    pending: None,
                },
            );
        }
        None => {
            if let Some(owned) = state.owned.get_mut(agent) {
                owned.remove(&action.server);
                if owned.is_empty() {
                    state.owned.remove(agent);
                }
            }
        }
    }
}
