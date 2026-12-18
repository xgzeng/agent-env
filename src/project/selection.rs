//! Resolve direct selections, preset membership, exclusions and eligible targets.
use super::Manifest;
use crate::ResourceKind;
use crate::registry::Registry;

/// Preserve an existing deployment when its definition or preset cannot be resolved.
pub(super) fn retain_unresolved(selected: bool, missing_preset: bool, disabled: bool) -> bool {
    !disabled && (selected || missing_preset)
}

impl Manifest {
    /// Resolves project MCP server selections against the definitions currently available.
    #[must_use]
    pub fn mcp_selection(&self, registry: &Registry) -> McpSelection {
        let mut presets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (id, preset) in &registry.presets {
            let key = preset.name.trim().to_owned();
            presets.insert(key, preset.mcps.clone());
            presets
                .entry(id.clone())
                .or_insert_with(|| preset.mcps.clone());
        }
        let servers: BTreeSet<String> = registry.mcp_servers.keys().cloned().collect();
        let mut server_key_to_id = BTreeMap::new();
        for id in registry.mcp_servers.keys() {
            server_key_to_id.insert(id.clone(), id.clone());
            server_key_to_id.insert(registry.server_key(id).to_owned(), id.clone());
        }
        resolve_selection(
            &self.presets,
            &self.mcps,
            &presets,
            &servers,
            &server_key_to_id,
        )
    }

    /// Enabled selections of the requested kind with no registry definition.
    #[must_use]
    pub fn missing_enabled(&self, registry: &Registry, kind: ResourceKind) -> BTreeSet<String> {
        let selection = self.mcp_selection(registry);
        match kind {
            ResourceKind::McpServer => selection
                .missing_servers
                .intersection(&selection.enabled_servers)
                .cloned()
                .collect(),
            ResourceKind::Preset => selection.missing_presets,
            ResourceKind::Skill => BTreeSet::new(),
        }
    }
}

use std::collections::{BTreeMap, BTreeSet};

use crate::project::manifest::ToggleMap;

/// Effective selection and unresolved IDs from a valid MCP registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSelection {
    /// Selected internal server IDs, including manifest keys whose definitions are missing.
    pub enabled_servers: BTreeSet<String>,
    /// Explicitly disabled internal server IDs, including missing manifest keys.
    pub disabled_servers: BTreeSet<String>,
    /// Selected preset keys whose membership is unknown.
    pub missing_presets: BTreeSet<String>,
    /// Unknown server keys referenced directly, by overrides, or by selected presets.
    pub missing_servers: BTreeSet<String>,
}

/// Resolves known preset MCP members and direct selections, then applies server exclusions.
///
/// Keys in `presets_cfg` are matched against human-readable preset keys in `preset_members`.
/// Keys in `mcps_cfg` are mapped through `server_key_to_id` (human-readable name or registry ID
/// -> internal server ID).
#[must_use]
fn resolve_selection(
    presets_cfg: &ToggleMap,
    mcps_cfg: &ToggleMap,
    preset_members: &BTreeMap<String, BTreeSet<String>>,
    server_ids: &BTreeSet<String>,
    server_key_to_id: &BTreeMap<String, String>,
) -> McpSelection {
    let resolve_server = |key: &str| {
        server_key_to_id
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    };
    let mut enabled_servers: BTreeSet<_> = mcps_cfg.enabled_keys().map(&resolve_server).collect();
    let mut missing_presets = BTreeSet::new();
    for key in presets_cfg.enabled_keys() {
        match preset_members.get(key) {
            Some(members) => enabled_servers.extend(members.iter().cloned()),
            None => {
                missing_presets.insert(key.to_owned());
            }
        }
    }

    let disabled_servers: BTreeSet<_> = mcps_cfg.disabled_keys().map(&resolve_server).collect();

    // Report missing definitions even when an explicit override disables them.
    let missing_servers = enabled_servers
        .iter()
        .chain(&disabled_servers)
        .filter(|id| !server_ids.contains(*id))
        .cloned()
        .collect();
    for id in &disabled_servers {
        enabled_servers.remove(id);
    }

    McpSelection {
        enabled_servers,
        disabled_servers,
        missing_presets,
        missing_servers,
    }
}

/// Returns installed MCP agent keys enabled for this project.
#[must_use]
pub fn eligible_agents<'a>(
    enabled: &BTreeSet<String>,
    installed_agents: &'a BTreeSet<String>,
    supported_keys: &BTreeSet<String>,
) -> BTreeSet<&'a str> {
    installed_agents
        .iter()
        .filter(|key| supported_keys.contains(key.as_str()) && enabled.contains(*key))
        .map(String::as_str)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{eligible_agents, resolve_selection};
    use crate::project::manifest::ToggleMap;

    #[test]
    fn overlapping_presets_respect_exclusions_and_preserve_missing_ids() {
        let mut presets_cfg = ToggleMap::default();
        presets_cfg.enable("alpha");
        presets_cfg.enable("beta");
        presets_cfg.enable("missing-preset");
        presets_cfg.enable("skill-only");
        let mut mcps_cfg = ToggleMap::default();
        mcps_cfg.enable("direct");
        mcps_cfg.enable("missing-server");
        mcps_cfg.disable("blocked");
        mcps_cfg.disable("disabled-missing");
        let presets = [
            ("alpha".into(), ["shared".into(), "blocked".into()].into()),
            ("beta".into(), ["shared".into(), "other".into()].into()),
            ("skill-only".into(), BTreeSet::new()),
        ]
        .into();
        let servers: BTreeSet<String> = [
            "shared".into(),
            "blocked".into(),
            "direct".into(),
            "other".into(),
        ]
        .into();
        let server_key_to_id = servers.iter().map(|id| (id.clone(), id.clone())).collect();

        let selection = resolve_selection(
            &presets_cfg,
            &mcps_cfg,
            &presets,
            &servers,
            &server_key_to_id,
        );
        assert_eq!(
            selection.enabled_servers,
            [
                "direct".into(),
                "missing-server".into(),
                "other".into(),
                "shared".into()
            ]
            .into()
        );
        assert_eq!(
            selection.disabled_servers,
            ["blocked".into(), "disabled-missing".into()].into()
        );
        assert_eq!(selection.missing_presets, ["missing-preset".into()].into());
        assert_eq!(
            selection.missing_servers,
            ["disabled-missing".into(), "missing-server".into()].into()
        );

        presets_cfg.remove("alpha");
        assert_eq!(
            resolve_selection(
                &presets_cfg,
                &mcps_cfg,
                &presets,
                &servers,
                &server_key_to_id,
            ),
            selection
        );
    }

    #[test]
    fn agent_eligibility_respects_installed_supported_and_project_selection() {
        let installed: BTreeSet<String> = ["codex".into(), "unsupported".into()].into();
        let supported: BTreeSet<String> = ["codex".into(), "claude_code".into()].into();
        let mut project = BTreeSet::new();
        assert!(eligible_agents(&project, &installed, &supported).is_empty());
        project.extend(installed.iter().cloned());
        project.insert("claude_code".into());
        assert_eq!(
            eligible_agents(&project, &installed, &supported),
            ["codex"].into()
        );

        project.remove("codex");
        assert!(eligible_agents(&project, &installed, &supported).is_empty());
    }
}
