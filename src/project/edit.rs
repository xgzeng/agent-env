//! Declarative manifest edits, CLI name resolution, and unified override rules.

use std::collections::BTreeSet;
use std::path::Path;

use crate::ResourceKind;
use crate::blocker::HardBlocker;
use crate::fs_ops::validate_skill_name;
use crate::project::manifest::{Manifest, ToggleMap};
use crate::project::plan::GitignorePlan;
use crate::project::state::ProjectState;
use crate::registry::{Registry, RegistryLoad};

/// A single declarative change applied to `.agent-env.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Enable or disable a preset, skill, or MCP server.
    Set {
        kind: ResourceKind,
        name: String,
        enabled: bool,
    },
    /// Enable (`true`) or exclude (`false`) a coding agent for this project.
    Agent { key: String, enabled: bool },
    /// Select all currently installed agents.
    ResetAgents,
    /// Enable or disable managed `.gitignore` updates.
    Gitignore {
        enabled: bool,
        /// Whether to persist `gitignore` into `.agent-env.toml` even if the manifest does not exist yet.
        create_manifest: bool,
    },
    /// Ensure `.agent-env.toml` exists on disk even when all tables are empty.
    Init,
}

/// Scope of deployed content refreshes (`sync --update` or per-item Repair).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Refresh {
    /// Reconcile missing/stale deployments and links without overwriting outdated/modified skill copies.
    #[default]
    None,
    /// Refresh/repair the specified items (for presets, expands to their member skills and MCP servers).
    Items(BTreeSet<(ResourceKind, String)>),
    /// Refresh all outdated skill copies from the central library.
    All,
}

/// Unified project mutation and reconciliation request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    /// Ordered declarative edits applied to `.agent-env.toml` before planning reconciliation.
    pub edits: Vec<Edit>,
    /// Content refresh / repair target scope.
    pub refresh: Refresh,
}

impl Request {
    /// Creates an empty reconciliation request (`agent-env sync`).
    #[must_use]
    pub fn sync() -> Self {
        Self::default()
    }

    /// Creates a full content-refresh reconciliation request (`agent-env sync --update`).
    #[must_use]
    pub fn sync_update() -> Self {
        Self {
            edits: Vec::new(),
            refresh: Refresh::All,
        }
    }

    /// Creates an `agent-env init` request.
    #[must_use]
    pub fn init() -> Self {
        Self::from_edit(Edit::Init)
    }

    /// Wraps a single [`Edit`] with [`Refresh::None`].
    #[must_use]
    pub fn from_edit(edit: Edit) -> Self {
        Self {
            edits: vec![edit],
            refresh: Refresh::None,
        }
    }

    /// Wraps a sequence of [`Edit`]s with [`Refresh::None`].
    #[must_use]
    pub fn from_edits(edits: Vec<Edit>) -> Self {
        Self {
            edits,
            refresh: Refresh::None,
        }
    }

    /// Combines multiple requests in order into a single atomic request.
    #[must_use]
    pub fn batch(requests: impl IntoIterator<Item = Self>) -> Self {
        let mut edits = Vec::new();
        let mut refresh = Refresh::None;
        for req in requests {
            edits.extend(req.edits);
            refresh = match (refresh, req.refresh) {
                (Refresh::All, _) | (_, Refresh::All) => Refresh::All,
                (Refresh::None, other) => other,
                (other, Refresh::None) => other,
                (Refresh::Items(mut a), Refresh::Items(b)) => {
                    a.extend(b);
                    Refresh::Items(a)
                }
            };
        }
        Self { edits, refresh }
    }

    /// Enables or disables a single project item (`Preset`, `Skill`, or `McpServer`).
    #[must_use]
    pub fn set(kind: ResourceKind, name: impl Into<String>, enabled: bool) -> Self {
        Self::from_edit(Edit::Set {
            kind,
            name: name.into(),
            enabled,
        })
    }

    /// Repairs/refreshes a single project item (`Preset`, `Skill`, or `McpServer`) without changing selection.
    #[must_use]
    pub fn repair(kind: ResourceKind, name: impl Into<String>) -> Self {
        Self {
            edits: Vec::new(),
            refresh: Refresh::Items(BTreeSet::from([(kind, name.into())])),
        }
    }

    /// Enables one or more skills by name.
    #[must_use]
    pub fn enable_skills(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::set_many(ResourceKind::Skill, names, true)
    }

    /// Disables one or more skills by name.
    #[must_use]
    pub fn disable_skills(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::set_many(ResourceKind::Skill, names, false)
    }

    /// Refreshes one or more deployed skills from the central library.
    #[must_use]
    pub fn update_skills(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let items = names
            .into_iter()
            .map(|name| (ResourceKind::Skill, name.into()))
            .collect();
        Self {
            edits: Vec::new(),
            refresh: Refresh::Items(items),
        }
    }

    /// Enables one or more presets by name.
    #[must_use]
    pub fn enable_presets(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::set_many(ResourceKind::Preset, names, true)
    }

    /// Disables one or more presets by name.
    #[must_use]
    pub fn disable_presets(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::set_many(ResourceKind::Preset, names, false)
    }

    /// Enables one or more MCP servers by name.
    #[must_use]
    pub fn enable_mcps(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::set_many(ResourceKind::McpServer, names, true)
    }

    /// Disables one or more MCP servers by name.
    #[must_use]
    pub fn disable_mcps(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::set_many(ResourceKind::McpServer, names, false)
    }

    /// Enables one or more project agents by key.
    #[must_use]
    pub fn enable_agents(keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::from_edits(
            keys.into_iter()
                .map(|key| Edit::Agent {
                    key: key.into(),
                    enabled: true,
                })
                .collect(),
        )
    }

    /// Excludes one or more project agents by key.
    #[must_use]
    pub fn disable_agents(keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::from_edits(
            keys.into_iter()
                .map(|key| Edit::Agent {
                    key: key.into(),
                    enabled: false,
                })
                .collect(),
        )
    }

    /// Selects all currently installed agents.
    #[must_use]
    pub fn reset_agents() -> Self {
        Self::from_edit(Edit::ResetAgents)
    }

    /// Sets `gitignore = enabled` in `.agent-env.toml` and reconciles `.gitignore` (interactive toggle).
    #[must_use]
    pub fn set_gitignore(enabled: bool) -> Self {
        Self::from_edit(Edit::Gitignore {
            enabled,
            create_manifest: true,
        })
    }

    /// Refreshes or removes the managed `.gitignore` block (`agent-env gitignore [--remove]`),
    /// updating `.agent-env.toml` only when it already exists on disk.
    #[must_use]
    pub fn cli_gitignore(enabled: bool) -> Self {
        Self::from_edit(Edit::Gitignore {
            enabled,
            create_manifest: false,
        })
    }

    fn set_many(
        kind: ResourceKind,
        names: impl IntoIterator<Item = impl Into<String>>,
        enabled: bool,
    ) -> Self {
        Self::from_edits(
            names
                .into_iter()
                .map(|name| Edit::Set {
                    kind,
                    name: name.into(),
                    enabled,
                })
                .collect(),
        )
    }
}

/// Resolves CLI `enable` / `disable` arguments across both skills and MCP servers before planning.
///
/// A single name matching both a skill and an MCP server produces two [`Edit::Set`] entries.
/// Unknown names on `enable` return Class A [`HardBlocker`]s without touching disk.
pub fn resolve_cli_items(
    catalog: &Registry,
    registry_load: Option<&RegistryLoad>,
    manifest: &Manifest,
    state: &ProjectState,
    owned_mcps: &BTreeSet<String>,
    names: &[String],
    enabled: bool,
) -> std::result::Result<Request, Vec<HardBlocker>> {
    let loaded_reg = registry_load.and_then(RegistryLoad::registry);
    let mut edits = Vec::new();
    let mut blockers = Vec::new();

    for name in names {
        let in_skills = catalog.find_skill(name).is_some()
            || (!enabled && (manifest.skills.contains(name) || state.skills.contains_key(name)));

        let in_registry = loaded_reg.is_some_and(|reg| {
            reg.resolve_server_id(name).is_some()
                || (!enabled
                    && manifest.presets.enabled_keys().any(|key| {
                        reg.find_preset(key)
                            .is_some_and(|(_, preset)| preset.mcps.contains(name))
                    }))
        });
        let configured_mcp = manifest.mcps.contains(name)
            || (!enabled && owned_mcps.contains(name))
            || loaded_reg.is_some_and(|reg| {
                reg.resolve_server_id(name)
                    .is_some_and(|id| manifest.mcps.contains(reg.server_key(id)))
            });
        let in_mcp = in_registry || (!enabled && configured_mcp);

        if in_skills || (!enabled && !in_mcp) {
            edits.push(Edit::Set {
                kind: ResourceKind::Skill,
                name: name.clone(),
                enabled,
            });
        }
        if in_mcp {
            edits.push(Edit::Set {
                kind: ResourceKind::McpServer,
                name: name.clone(),
                enabled,
            });
        }
        if enabled && !in_skills && !in_mcp {
            if let Some(RegistryLoad::Failed(reason)) = registry_load {
                blockers.push(HardBlocker::new(reason.clone()));
            } else {
                blockers.push(HardBlocker::new(format!(
                    "unknown skill or MCP server: '{name}'"
                )));
            }
        }
    }

    if !blockers.is_empty() {
        return Err(blockers);
    }
    Ok(Request::from_edits(edits))
}

/// Planner side-effects produced by applying a [`Request`] to a [`Manifest`].
#[derive(Debug, Default)]
pub(crate) struct EditOutcome {
    pub ensure_manifest_saved: bool,
    pub explicit_disable_skills: BTreeSet<String>,
    pub explicit_disable_mcps: BTreeSet<String>,
    pub update_all: bool,
    pub update_skills: BTreeSet<String>,
    pub gitignore_override: Option<GitignorePlan>,
    pub hard_blockers: Vec<HardBlocker>,
}

/// Inputs available when applying declarative [`Edit`]s to a copy of the project manifest.
pub(crate) struct EditContext<'a> {
    pub catalog: &'a Registry,
    pub registry_load: Option<&'a RegistryLoad>,
    pub registry_path: Option<&'a Path>,
    pub deployed_skills: &'a BTreeSet<String>,
    pub owned_mcps: &'a BTreeSet<String>,
    pub manifest_exists: bool,
}

/// Applies [`Request`] edits and refresh targets to `manifest`, collecting any Class A blockers.
pub(crate) fn apply_request(
    request: &Request,
    manifest: &mut Manifest,
    ctx: &EditContext<'_>,
) -> EditOutcome {
    let mut out = EditOutcome::default();
    let loaded_reg = ctx.registry_load.and_then(RegistryLoad::registry);

    for edit in &request.edits {
        match edit {
            Edit::Init => out.ensure_manifest_saved = true,
            Edit::Gitignore {
                enabled,
                create_manifest,
            } => {
                out.gitignore_override = Some(if *enabled {
                    GitignorePlan::Sync
                } else {
                    GitignorePlan::Remove
                });
                if ctx.manifest_exists || *create_manifest {
                    manifest.gitignore = *enabled;
                }
            }
            Edit::ResetAgents => {
                manifest.agents.clone_from(&ctx.catalog.installed_agents);
                out.ensure_manifest_saved = true;
            }
            Edit::Agent { key, enabled } => {
                if let Err(error) =
                    crate::agent::check_toggle_eligible(key, &ctx.catalog.installed_agents)
                {
                    out.hard_blockers
                        .push(HardBlocker::new(format!("{error:#}")));
                    continue;
                }
                out.ensure_manifest_saved = true;
                if *enabled {
                    manifest.agents.insert(key.clone());
                } else {
                    manifest.agents.remove(key);
                }
            }
            Edit::Set {
                kind,
                name,
                enabled,
            } => apply_set(*kind, name, *enabled, manifest, ctx, loaded_reg, &mut out),
        }
    }

    match &request.refresh {
        Refresh::None => {}
        Refresh::All => out.update_all = true,
        Refresh::Items(items) => {
            for (kind, id) in items {
                match kind {
                    ResourceKind::Skill => match validate_skill_name(id) {
                        Ok(()) => {
                            out.update_skills.insert(id.clone());
                        }
                        Err(hb) => out.hard_blockers.push(hb),
                    },
                    ResourceKind::Preset => {
                        if let Some((_, preset)) = loaded_reg.and_then(|reg| reg.find_preset(id)) {
                            out.update_skills.extend(preset.skills.iter().cloned());
                        }
                    }
                    ResourceKind::McpServer => {}
                }
            }
        }
    }

    out
}

fn apply_set(
    kind: ResourceKind,
    name: &str,
    desired: bool,
    manifest: &mut Manifest,
    ctx: &EditContext<'_>,
    loaded_reg: Option<&Registry>,
    out: &mut EditOutcome,
) {
    match kind {
        ResourceKind::Preset => {
            if desired {
                if let Some(RegistryLoad::Failed(reason)) = ctx.registry_load {
                    out.hard_blockers.push(HardBlocker::new(reason.clone()));
                    return;
                }
                let Some((reg_id, preset)) = loaded_reg.and_then(|reg| reg.find_preset(name))
                else {
                    out.hard_blockers.push(HardBlocker::new(format!(
                        "missing preset in registry: '{name}'"
                    )));
                    return;
                };
                let canonical = preset.name.trim();
                if name != canonical {
                    manifest.presets.remove(name);
                }
                if reg_id != canonical {
                    manifest.presets.remove(reg_id);
                }
                manifest.presets.enable(canonical.to_owned());
            } else {
                manifest.presets.remove(name);
                if let Some((reg_id, preset)) = loaded_reg.and_then(|reg| reg.find_preset(name)) {
                    manifest.presets.remove(reg_id);
                    manifest.presets.remove(preset.name.trim());
                }
            }
        }
        ResourceKind::Skill => {
            if let Err(hb) = validate_skill_name(name) {
                out.hard_blockers.push(hb);
                return;
            }
            if desired {
                if ctx.catalog.find_skill(name).is_none() {
                    out.hard_blockers.push(HardBlocker::new(format!(
                        "missing skill in Skills Manager library: '{name}'"
                    )));
                    return;
                }
                out.explicit_disable_skills.remove(name);
                let covered = covered_by_preset(manifest, loaded_reg, ResourceKind::Skill, name);
                set_override(&mut manifest.skills, name, true, covered, false);
            } else {
                out.explicit_disable_skills.insert(name.to_owned());
                let covered = covered_by_preset(manifest, loaded_reg, ResourceKind::Skill, name);
                let any_missing = has_missing_preset(manifest, loaded_reg);
                let retained = any_missing
                    && (ctx.deployed_skills.contains(name) || manifest.skills.is_disabled(name));
                set_override(&mut manifest.skills, name, false, covered, retained);
            }
        }
        ResourceKind::McpServer => {
            if name.trim().is_empty() || name.chars().any(char::is_control) {
                out.hard_blockers.push(HardBlocker::new(
                    "MCP apply stopped: invalid MCP selection name",
                ));
                return;
            }
            if desired {
                match ctx.registry_load {
                    Some(RegistryLoad::Failed(reason)) => {
                        out.hard_blockers.push(HardBlocker::new(reason.clone()));
                    }
                    None | Some(RegistryLoad::Absent) => {
                        let msg = match ctx.registry_path {
                            Some(path) => format!(
                                "MCP apply stopped: MCP registry is missing at '{}'",
                                path.display()
                            ),
                            None => "MCP apply stopped: MCP registry is unavailable".to_owned(),
                        };
                        out.hard_blockers.push(HardBlocker::new(msg));
                    }
                    Some(RegistryLoad::Loaded(reg)) => {
                        let Some(id) = reg.resolve_server_id(name) else {
                            out.hard_blockers.push(HardBlocker::new(format!(
                                "MCP apply stopped: unknown MCP selection '{name}'"
                            )));
                            return;
                        };
                        let canonical = reg.server_key(id).to_owned();
                        if name != canonical {
                            manifest.mcps.remove(name);
                        }
                        out.explicit_disable_mcps.remove(&canonical);
                        let covered = covered_by_preset(
                            manifest,
                            Some(reg),
                            ResourceKind::McpServer,
                            &canonical,
                        );
                        set_override(&mut manifest.mcps, &canonical, true, covered, false);
                    }
                }
            } else {
                let canonical = loaded_reg
                    .and_then(|reg| {
                        reg.resolve_server_id(name)
                            .map(|id| reg.server_key(id).to_owned())
                    })
                    .unwrap_or_else(|| name.to_owned());
                if name != canonical {
                    manifest.mcps.remove(name);
                }
                out.explicit_disable_mcps.insert(canonical.clone());
                let covered =
                    covered_by_preset(manifest, loaded_reg, ResourceKind::McpServer, &canonical);
                let any_missing = has_missing_preset(manifest, loaded_reg);
                let retained = any_missing
                    && (ctx.owned_mcps.contains(&canonical)
                        || manifest.mcps.is_disabled(&canonical));
                set_override(&mut manifest.mcps, &canonical, false, covered, retained);
            }
        }
    }
}

/// Unified override rule shared by skills and MCP servers:
/// if `desired` matches what presets already provide (`inherited`), remove any explicit entry;
/// otherwise store `desired` explicitly.
pub(crate) fn set_override(
    map: &mut ToggleMap,
    name: &str,
    desired: bool,
    covered: bool,
    retained_by_missing_preset: bool,
) {
    let inherited = if desired {
        covered
    } else {
        covered || retained_by_missing_preset
    };
    if desired == inherited {
        map.remove(name);
    } else if desired {
        map.enable(name.to_owned());
    } else {
        map.disable(name.to_owned());
    }
}

fn covered_by_preset(
    manifest: &Manifest,
    registry: Option<&Registry>,
    kind: ResourceKind,
    name: &str,
) -> bool {
    let Some(registry) = registry else {
        return false;
    };
    manifest.presets.enabled_keys().any(|preset_key| {
        registry
            .find_preset(preset_key)
            .is_some_and(|(_, preset)| match kind {
                ResourceKind::Skill => preset.skills.contains(name),
                ResourceKind::McpServer => preset
                    .mcps
                    .iter()
                    .any(|id| id == name || registry.server_key(id) == name),
                ResourceKind::Preset => false,
            })
    })
}

fn has_missing_preset(manifest: &Manifest, registry: Option<&Registry>) -> bool {
    manifest
        .presets
        .enabled_keys()
        .any(|preset_key| registry.is_none_or(|reg| reg.find_preset(preset_key).is_none()))
}

#[cfg(test)]
mod tests {
    use super::set_override;
    use crate::project::manifest::ToggleMap;

    #[test]
    fn set_override_removes_redundant_entries_and_preserves_missing_preset_exclusions() {
        let mut map = ToggleMap::default();

        // Direct enable when not covered -> true
        set_override(&mut map, "item", true, false, false);
        assert!(map.is_enabled("item"));

        // Disable when not covered and not retained -> removed
        set_override(&mut map, "item", false, false, false);
        assert!(!map.contains("item"));

        // Disable when covered by preset -> false override
        set_override(&mut map, "item", false, true, false);
        assert!(map.is_disabled("item"));

        // Re-enable when covered by preset -> override removed (inherits from preset)
        set_override(&mut map, "item", true, true, false);
        assert!(!map.contains("item"));

        // Disable when missing preset retains deployment -> false override
        set_override(&mut map, "item", false, false, true);
        assert!(map.is_disabled("item"));
    }
}
