//! Shared MCP relinquishment workflow using the same project lock as skill operations.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};

use crate::agent::{self, AgentAdapter};
use crate::fs_ops::{LockOutcome, ProjectLock};
use crate::mcp::valid_id;

use super::exec::Approval;
use super::journal::{EntryState, Fingerprint, OwnedEntry, State};

fn acquire_lock(root: &Path, protected: &[PathBuf]) -> Result<ProjectLock> {
    match ProjectLock::try_acquire(root, protected)? {
        LockOutcome::Acquired(lock) => Ok(lock),
        LockOutcome::Blocked(blocker) => bail!("{blocker}"),
    }
}

/// Reviewed relinquishment bound to a project, agent, server, and observed entry.
#[derive(Debug)]
pub struct Relinquishment {
    root: PathBuf,
    agent: &'static str,
    id: String,
    live: EntryState,
    ownership: OwnedEntry,
}

/// Reads the conflicted entry and captures the exact scope for approval.
///
/// # Errors
///
/// Reports invalid IDs, unknown agents, malformed input, and entries without a recovery conflict.
pub fn review_relinquishment(
    root: &Path,
    protected: &[PathBuf],
    agent_key: &str,
    id: &str,
) -> Result<Relinquishment> {
    if !valid_id(id) {
        bail!("MCP apply stopped: invalid MCP server ID");
    }
    let adapter = agent::find(agent_key)
        .filter(|a| a.supports_mcp())
        .ok_or_else(|| anyhow!("MCP apply stopped: unknown MCP target agent '{agent_key}'"))?;
    adapter.mcp_capabilities().require_recovery(adapter)?;
    let root = crate::fs_ops::canonicalize_project_root(root)?;
    let initial = State::load(&root, protected)?;
    let (live, connection) = live_entry(&root, protected, adapter, id)?;
    let ownership = initial
        .owned
        .get(adapter.key())
        .and_then(|entries| entries.get(id))
        .copied()
        .unwrap_or_default();
    if !ownership.conflicted(live, connection) {
        bail!("MCP apply stopped: no conflicting MCP recovery record for that agent and server");
    }
    Ok(Relinquishment {
        root,
        agent: adapter.key(),
        id: id.into(),
        live,
        ownership,
    })
}

/// Applies an approved relinquishment while leaving the observed native entry intact.
///
/// # Errors
///
/// Reports missing approval, stale review, lock contention and persistence failures.
pub fn apply_relinquishment(
    review: Relinquishment,
    protected: &[PathBuf],
    approval: Approval,
) -> Result<()> {
    let Relinquishment {
        root,
        agent,
        id,
        live,
        ownership,
    } = review;
    let adapter = agent::find(agent)
        .filter(|a| a.supports_mcp())
        .ok_or_else(|| anyhow!("MCP apply stopped: unknown MCP target agent '{agent}'"))?;
    if approval != Approval::Confirmed {
        bail!(
            "MCP apply stopped: Review relinquishing '{id}' for {}. Run with --force to confirm.",
            adapter.display_name(),
        );
    }
    let lock = acquire_lock(&root, protected)?;
    adapter.mcp_capabilities().require_recovery(adapter)?;
    let mut state = State::load(&root, protected)?;
    if state.owned.get(agent).and_then(|entries| entries.get(&id)) != Some(&ownership)
        || live_entry(&root, protected, adapter, &id)?.0 != live
    {
        bail!("MCP apply stopped: MCP ownership or entry changed. Review and re-run");
    }
    if let Some(owned) = state.owned.get_mut(agent) {
        owned.remove(&id);
        if owned.is_empty() {
            state.owned.remove(agent);
        }
    }
    state.save(&lock, protected)
}

/// Reviews and applies a single CLI relinquishment request.
///
/// # Errors
///
/// Reports invalid IDs, non-conflicted entries, missing approval or stale inputs.
pub fn relinquish(
    root: &Path,
    protected: &[PathBuf],
    agent_key: &str,
    id: &str,
    approval: Approval,
) -> Result<()> {
    let review = review_relinquishment(root, protected, agent_key, id)?;
    apply_relinquishment(review, protected, approval)
}

fn live_entry(
    root: &Path,
    protected: &[PathBuf],
    adapter: &dyn AgentAdapter,
    id: &str,
) -> Result<(EntryState, Option<Fingerprint>)> {
    let (_, entries) = adapter.inspect_mcp(root, protected)?;
    Ok(entries.get(id).map_or((EntryState::Absent, None), |e| {
        (EntryState::Present(e.full), Some(e.connection))
    }))
}
