//! Shared MCP command workflows that use the same project lock as skill operations.

use std::env;
use std::path::{Path, PathBuf};

use crate::config::{self, Manifest};
use crate::error::{AppError, HardBlocker};
use crate::fs_ops::ProjectLock;
use crate::skills_manager::Catalog;

use super::exec::{Approval, Outcome, apply_locked, sync_directory};
use super::journal::{EntryState, Fingerprint, Recovery, State};
use super::paths::Target;
use super::plan::{Plan, plan, read_native};
use super::registry::{self, valid_id};
use super::resolve_selection;

/// A typed selection change affecting a project's manifest only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionChange {
    /// Select a server explicitly and clear any exclusion.
    EnableServer(String),
    /// Exclude a server even if a preset includes it.
    DisableServer(String),
    /// Select all known members of a preset.
    EnablePreset(String),
    /// Remove the preset selection, retaining per-server overrides.
    DisablePreset(String),
}

/// Resolves the per-user registry path from the same home as the CLI catalog.
///
/// # Errors
///
/// Reports a missing home directory environment variable.
pub fn registry_path() -> Result<PathBuf, AppError> {
    let home = env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| AppError::McpApply {
            reason: "HOME is required to locate the MCP registry".into(),
        })?;
    let xdg = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    Ok(registry::registry_path(&home, xdg.as_deref()))
}

/// Computes protected user and catalog paths for an MCP operation.
#[must_use]
pub fn protected_paths(catalog: &Catalog) -> Vec<PathBuf> {
    let home = env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from);
    catalog.protected_paths(home.as_deref())
}

/// Stages a batch of selections under the project lock without applying native config changes.
///
/// # Errors
///
/// Rejects invalid IDs, missing enable targets, and manifest write errors.
pub fn stage_selections(
    root: &Path,
    registry_path: &Path,
    changes: &[SelectionChange],
    protected: &[PathBuf],
) -> Result<bool, AppError> {
    let _lock = ProjectLock::try_acquire(root, protected)?;
    let original = Manifest::load(root)?;
    let mut updated = original.clone();
    change_selections(&mut updated, changes, registry_path)?;
    updated.normalize();
    let mut original = original;
    original.normalize();
    if updated == original {
        return Ok(false);
    }
    updated.save(root, protected)?;
    sync_directory(root)?;
    Ok(true)
}

/// Updates a draft without writing project files.
///
/// # Errors
///
/// Validates IDs and requires a valid registry definition before enabling a selection.
pub fn change_selection(
    manifest: &mut Manifest,
    change: &SelectionChange,
    registry_path: &Path,
) -> Result<(), AppError> {
    change_selections(manifest, std::slice::from_ref(change), registry_path)
}

fn change_selections(
    manifest: &mut Manifest,
    changes: &[SelectionChange],
    registry_path: &Path,
) -> Result<(), AppError> {
    let registry = if changes.iter().any(|change| {
        matches!(
            change,
            SelectionChange::EnableServer(_) | SelectionChange::EnablePreset(_)
        )
    }) {
        registry::load(registry_path)?
    } else {
        None
    };
    change_selections_from_registry(manifest, changes, registry.as_ref(), registry_path)
}

pub(crate) fn change_selections_from_registry(
    manifest: &mut Manifest,
    changes: &[SelectionChange],
    registry: Option<&registry::Registry>,
    registry_path: &Path,
) -> Result<(), AppError> {
    for change in changes {
        let id = match change {
            SelectionChange::EnableServer(id)
            | SelectionChange::DisableServer(id)
            | SelectionChange::EnablePreset(id)
            | SelectionChange::DisablePreset(id) => id,
        };
        if !valid_id(id) {
            return Err(AppError::McpApply {
                reason: "invalid MCP selection ID".into(),
            });
        }
        let exists = match (change, registry) {
            (SelectionChange::EnableServer(id), Some(registry)) => {
                registry.servers.contains_key(id)
            }
            (SelectionChange::EnablePreset(id), Some(registry)) => {
                registry.presets.contains_key(id)
            }
            (SelectionChange::EnableServer(_) | SelectionChange::EnablePreset(_), None) => {
                return Err(AppError::McpApply {
                    reason: format!("MCP registry is missing at '{}'", registry_path.display()),
                });
            }
            _ => true,
        };
        if !exists {
            return Err(AppError::McpApply {
                reason: format!("unknown MCP selection '{id}'"),
            });
        }
    }
    for change in changes {
        apply_selection(manifest, change);
    }
    Ok(())
}

fn apply_selection(manifest: &mut Manifest, change: &SelectionChange) {
    match change {
        SelectionChange::EnableServer(id) => {
            manifest
                .mcp
                .servers
                .disabled
                .retain(|existing| existing != id);
            manifest.mcp.servers.enabled.push(id.clone());
        }
        SelectionChange::DisableServer(id) => {
            manifest
                .mcp
                .servers
                .enabled
                .retain(|existing| existing != id);
            manifest.mcp.servers.disabled.push(id.clone());
        }
        SelectionChange::EnablePreset(id) => manifest.mcp.presets.enabled.push(id.clone()),
        SelectionChange::DisablePreset(id) => manifest
            .mcp
            .presets
            .enabled
            .retain(|existing| existing != id),
    }
}

/// Applies only MCP work while bypassing the skill planner and ledger.
///
/// # Errors
///
/// Returns initial blockers, review requirements, and lock acquisition failures.
pub fn sync(
    root: &Path,
    registry_path: &Path,
    catalog: &Catalog,
    protected: &[PathBuf],
    approval: Approval,
) -> Result<Outcome, AppError> {
    let snapshot = config::snapshot_hash(&Manifest::path_in(root))?;
    let manifest = Manifest::load(root)?;
    let initial = plan(root, registry_path, &manifest, catalog, protected);
    validate(&initial, approval)?;
    if !initial.has_changes() && !crate::project_state::recovery_pending(root) {
        return Ok(Outcome {
            warnings: initial.warnings,
            ..Outcome::default()
        });
    }
    let manage_ignores =
        manifest.gitignore || crate::git::has_managed_gitignore_block(root, protected);
    if manage_ignores {
        crate::git::mcp_ignore_entries(root, protected)?;
    }
    let lock = ProjectLock::try_acquire(root, protected)?;
    if config::snapshot_hash(&Manifest::path_in(root))? != snapshot {
        return Err(HardBlocker::StaleSnapshot {
            changed_file: config::MANIFEST_FILE_NAME.into(),
        }
        .into());
    }
    let refreshed = plan(
        root,
        registry_path,
        &Manifest::load(root)?,
        catalog,
        protected,
    );
    validate(&refreshed, approval)?;
    if refreshed.files != initial.files || refreshed.state_snapshot != initial.state_snapshot {
        return Err(AppError::McpApply {
            reason: "the MCP plan changed; preview and re-run the command".into(),
        });
    }
    sync_directory(root)?;
    if manage_ignores {
        let entries = crate::git::mcp_ignore_entries(root, protected)?;
        crate::git::sync_gitignore(root, &entries, protected)?;
    }
    Ok(apply_locked(root, protected, &refreshed, approval, &lock))
}

/// Checks whether the plan can be applied with the supplied approval.
///
/// # Errors
///
/// Returns hard blockers before checking edit-loss approval requirements.
pub fn validate(plan: &Plan, approval: Approval) -> Result<(), AppError> {
    if !plan.blockers.is_empty() {
        return Err(AppError::McpApply {
            reason: plan.blockers.join("\n"),
        });
    }
    let confirmations = plan.confirmable_blockers();
    if approval == Approval::None && !confirmations.is_empty() {
        let detail = confirmations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        return Err(AppError::McpApply {
            reason: format!("{detail}\nRe-run with --force to approve these exact actions."),
        });
    }
    Ok(())
}

/// Reviewed relinquishment bound to a project, target, server, and observed entry.
#[derive(Debug)]
pub struct Relinquishment {
    root: PathBuf,
    target: Target,
    id: String,
    live: EntryState,
    state_snapshot: Option<Fingerprint>,
}

/// Reads the conflicted entry and captures the exact scope for approval.
///
/// # Errors
///
/// Reports invalid IDs, malformed input, and entries without a recovery conflict.
pub fn review_relinquishment(
    root: &Path,
    protected: &[PathBuf],
    target: Target,
    id: &str,
) -> Result<Relinquishment, AppError> {
    if !valid_id(id) {
        return Err(AppError::McpApply {
            reason: "invalid MCP server ID".into(),
        });
    }
    let root = crate::fs_ops::canonicalize_project_root(root)?;
    let (initial, state_snapshot) = State::read_snapshot(&root, protected)?;
    let live = live_entry(&root, protected, target, id)?;
    let entry = initial
        .pending
        .get(&target)
        .and_then(|pending| pending.entries.get(id));
    if !entry.is_some_and(|entry| entry.classify(live) == Recovery::Conflict) {
        return Err(AppError::McpApply {
            reason: "no conflicting MCP recovery record for that agent and server".into(),
        });
    }
    Ok(Relinquishment {
        root,
        target,
        id: id.into(),
        live,
        state_snapshot,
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
) -> Result<(), AppError> {
    let Relinquishment {
        root,
        target,
        id,
        live,
        state_snapshot,
    } = review;
    if approval != Approval::Confirmed {
        return Err(AppError::McpApply {
            reason: format!(
                "Review relinquishing '{id}' for {} at '{}'. Run with --force to confirm.",
                target.agent_key(),
                target.relative_path()
            ),
        });
    }
    let lock = ProjectLock::try_acquire(&root, protected)?;
    let (mut state, actual_snapshot) = State::read_snapshot(&root, protected)?;
    if actual_snapshot != state_snapshot || live_entry(&root, protected, target, &id)? != live {
        return Err(AppError::McpApply {
            reason: "MCP ownership or entry changed; review and re-run".into(),
        });
    }
    if let Some(pending) = state.pending.get_mut(&target) {
        pending.entries.remove(&id);
        if pending.entries.is_empty() && pending.staging.is_none() {
            state.pending.remove(&target);
        }
    }
    if let Some(owned) = state.owned.get_mut(&target) {
        owned.remove(&id);
        if owned.is_empty() {
            state.owned.remove(&target);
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
    target: Target,
    id: &str,
    approval: Approval,
) -> Result<(), AppError> {
    let review = review_relinquishment(root, protected, target, id)?;
    apply_relinquishment(review, protected, approval)
}

fn live_entry(
    root: &Path,
    protected: &[PathBuf],
    target: Target,
    id: &str,
) -> Result<EntryState, AppError> {
    let source = read_native(root, target, protected)?;
    let native = super::adapters::NativeConfig::parse(target, source.as_deref())?;
    native
        .entries()?
        .get(id)
        .map_or(Ok(EntryState::Absent), |entry| {
            entry.fingerprint(target).map(EntryState::Present)
        })
}

/// Selects which items to include in the MCP registry listing.
#[derive(Debug, Clone, Copy)]
pub enum RegistryListing {
    /// Include servers and presets.
    All,
    /// Include only presets.
    Presets,
}

/// Formats registry items and their effective project status.
#[must_use]
pub fn registry_listing(
    registry: &registry::Registry,
    manifest: &Manifest,
    listing: RegistryListing,
) -> String {
    let server_ids = registry.servers.keys().cloned().collect();
    let presets = registry
        .presets
        .iter()
        .map(|(id, preset)| (id.clone(), preset.members.clone()))
        .collect();
    let selection = resolve_selection(&manifest.mcp, &presets, &server_ids);
    let mut text = String::new();
    use std::fmt::Write;
    if matches!(listing, RegistryListing::All) {
        for (id, server) in &registry.servers {
            let status = if manifest.mcp.servers.disabled.contains(id) {
                "Disabled override"
            } else if selection.enabled_servers.contains(id) {
                "Enabled"
            } else {
                "Available"
            };
            let _ = writeln!(
                text,
                "MCP server [{}] {}: {status}",
                id,
                server.name.as_deref().unwrap_or(id)
            );
        }
    }
    for (id, preset) in &registry.presets {
        let status = if manifest.mcp.presets.enabled.contains(id) {
            "Enabled"
        } else {
            "Available"
        };
        let active = preset
            .members
            .intersection(&selection.enabled_servers)
            .count();
        let _ = writeln!(
            text,
            "MCP preset [{}] {}: {status} ({active}/{} members enabled)",
            id,
            preset.name.as_deref().unwrap_or(id),
            preset.members.len()
        );
    }
    text
}
