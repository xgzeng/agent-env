//! Resolve direct selections, preset membership, exclusions and eligible targets.
use super::Manifest;
use crate::ResourceKind;
use crate::registry::Registry;

use std::collections::BTreeSet;

impl Manifest {
    /// Resolves project MCP server selections against the definitions currently available.
    #[must_use]
    pub fn mcp_selection(&self, registry: &Registry) -> McpSelection {
        let resolve = |key: &str| registry.resolve_server_id(key).unwrap_or(key).to_owned();
        let mut enabled_servers: BTreeSet<_> = self.mcps.enabled_keys().map(resolve).collect();
        for members in self.presets.values() {
            enabled_servers.extend(members.mcps.iter().map(|name| resolve(name)));
        }
        let disabled_servers: BTreeSet<_> = self.mcps.disabled_keys().map(resolve).collect();
        let missing_servers = enabled_servers
            .union(&disabled_servers)
            .filter(|id| !registry.mcp_servers.contains_key(*id))
            .cloned()
            .collect();
        enabled_servers.retain(|id| !disabled_servers.contains(id));
        let missing_presets = self
            .presets
            .keys()
            .filter(|name| registry.find_preset(name).is_none())
            .cloned()
            .collect();
        McpSelection {
            enabled_servers,
            disabled_servers,
            missing_servers,
            missing_presets,
        }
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

/// Effective selection and unresolved IDs from a valid MCP registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSelection {
    /// Selected internal server IDs, including manifest keys whose definitions are missing.
    pub enabled_servers: BTreeSet<String>,
    /// Explicitly disabled internal server IDs, including missing manifest keys.
    pub disabled_servers: BTreeSet<String>,
    /// Selected preset keys missing from the registry.
    pub missing_presets: BTreeSet<String>,
    /// Unknown server keys referenced directly, by overrides, or by selected presets.
    pub missing_servers: BTreeSet<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_saved_presets_respect_exclusions_without_registry_definitions() {
        let mut manifest: Manifest = toml::from_str(
            r#"
            [presets.alpha]
            mcps = ["shared", "blocked"]
            [presets.beta]
            mcps = ["shared", "other"]
            [mcps]
            direct = true
            blocked = false
        "#,
        )
        .unwrap();
        let registry = Registry::default();
        let selection = manifest.mcp_selection(&registry);
        assert_eq!(
            selection.enabled_servers,
            ["direct".into(), "other".into(), "shared".into()].into()
        );
        assert_eq!(selection.disabled_servers, ["blocked".into()].into());
        assert_eq!(
            selection.missing_presets,
            ["alpha".into(), "beta".into()].into()
        );
        assert_eq!(selection.missing_servers.len(), 4);
        manifest.presets.remove("alpha");
        assert_eq!(
            manifest.mcp_selection(&registry).enabled_servers,
            selection.enabled_servers
        );
    }
}
