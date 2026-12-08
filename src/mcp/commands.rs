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
    let requires_registry = changes.iter().any(|change| {
        matches!(
            change,
            SelectionChange::EnableServer(_) | SelectionChange::EnablePreset(_)
        )
    });
    let registry = if requires_registry {
        registry::load(registry_path)?
    } else {
        registry::load(registry_path).ok().flatten()
    };
    change_selections_from_registry(manifest, changes, registry.as_ref(), registry_path)
}

fn valid_selection_key(key: &str) -> bool {
    !key.trim().is_empty() && !key.chars().any(char::is_control)
}

pub(crate) fn change_selections_from_registry(
    manifest: &mut Manifest,
    changes: &[SelectionChange],
    registry: Option<&registry::Registry>,
    registry_path: &Path,
) -> Result<(), AppError> {
    let mut resolved = Vec::with_capacity(changes.len());
    for change in changes {
        let key = match change {
            SelectionChange::EnableServer(id)
            | SelectionChange::DisableServer(id)
            | SelectionChange::EnablePreset(id)
            | SelectionChange::DisablePreset(id) => id,
        };
        if !valid_selection_key(key) {
            return Err(AppError::McpApply {
                reason: "invalid MCP selection name".into(),
            });
        }
        let manifest_key = match (change, registry) {
            (SelectionChange::EnableServer(key), Some(registry)) => {
                let Some(id) = registry.resolve_server_id(key) else {
                    return Err(AppError::McpApply {
                        reason: format!("unknown MCP selection '{key}'"),
                    });
                };
                registry.server_key(id).to_owned()
            }
            (SelectionChange::EnablePreset(key), Some(registry)) => {
                let Some(id) = registry.resolve_preset_id(key) else {
                    return Err(AppError::McpApply {
                        reason: format!("unknown MCP selection '{key}'"),
                    });
                };
                registry.preset_key(id).to_owned()
            }
            (SelectionChange::EnableServer(_) | SelectionChange::EnablePreset(_), None) => {
                return Err(AppError::McpApply {
                    reason: format!("MCP registry is missing at '{}'", registry_path.display()),
                });
            }
            (SelectionChange::DisableServer(key), Some(registry)) => registry
                .resolve_server_id(key)
                .map_or_else(|| key.clone(), |id| registry.server_key(id).to_owned()),
            (SelectionChange::DisablePreset(key), Some(registry)) => registry
                .resolve_preset_id(key)
                .map_or_else(|| key.clone(), |id| registry.preset_key(id).to_owned()),
            (SelectionChange::DisableServer(key) | SelectionChange::DisablePreset(key), None) => {
                key.clone()
            }
        };
        resolved.push((change, manifest_key));
    }
    for (change, manifest_key) in resolved {
        match change {
            SelectionChange::EnableServer(raw) => {
                if raw != &manifest_key {
                    manifest.mcps.remove(raw);
                }
                manifest.mcps.enable(manifest_key);
            }
            SelectionChange::DisableServer(raw) => {
                if raw != &manifest_key {
                    manifest.mcps.remove(raw);
                }
                manifest.mcps.disable(manifest_key);
            }
            SelectionChange::EnablePreset(raw) => {
                if raw != &manifest_key {
                    manifest.presets.remove(raw);
                }
                manifest.presets.enable(manifest_key);
            }
            SelectionChange::DisablePreset(raw) => {
                manifest.presets.remove(raw);
                manifest.presets.remove(&manifest_key);
            }
        }
    }
    Ok(())
}

pub(crate) fn apply_selection(manifest: &mut Manifest, change: &SelectionChange) {
    match change {
        SelectionChange::EnableServer(id) => manifest.mcps.enable(id.clone()),
        SelectionChange::DisableServer(id) => manifest.mcps.disable(id.clone()),
        SelectionChange::EnablePreset(id) => manifest.presets.enable(id.clone()),
        SelectionChange::DisablePreset(id) => {
            manifest.presets.remove(id);
        }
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
    super::capabilities::Capabilities::for_target(target).require_recovery(target)?;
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
    super::capabilities::Capabilities::for_target(target).require_recovery(target)?;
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
    catalog: &Catalog,
    listing: RegistryListing,
) -> String {
    let selection = registry.selection(manifest, catalog);
    let mut text = String::new();
    use std::fmt::Write;
    if matches!(listing, RegistryListing::All) {
        for (id, server) in &registry.servers {
            let status = if selection.disabled_servers.contains(id) {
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
        let status = if manifest.presets.is_enabled(registry.preset_key(id)) {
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
