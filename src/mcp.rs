//! Registry-independent resolution of project MCP selections and target agents.

pub mod adapters;
mod capabilities;
pub mod commands;
pub mod exec;
pub mod journal;
pub mod paths;
pub mod plan;
pub mod probe;
pub mod registry;
mod strict_json;

use std::collections::{BTreeMap, BTreeSet};
use std::{env, fs};

use rustix::fs::{Access, access};

use crate::config::{AgentsConfig, McpConfig};
use crate::skills_manager::AgentInfo;

/// Effective selection and unresolved IDs from a valid MCP registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSelection {
    /// Selected server IDs, including IDs whose definitions are missing.
    pub enabled_servers: BTreeSet<String>,
    /// Selected preset IDs whose membership is unknown.
    pub missing_presets: BTreeSet<String>,
    /// Unknown server IDs referenced directly, by overrides, or by selected presets.
    pub missing_servers: BTreeSet<String>,
}

/// Resolves known preset members and direct selections, then applies server exclusions.
#[must_use]
pub fn resolve_selection(
    config: &McpConfig,
    preset_members: &BTreeMap<String, BTreeSet<String>>,
    server_ids: &BTreeSet<String>,
) -> McpSelection {
    let mut enabled_servers: BTreeSet<_> = config.servers.enabled.iter().cloned().collect();
    let mut missing_presets = BTreeSet::new();
    for id in &config.presets.enabled {
        match preset_members.get(id) {
            Some(members) => enabled_servers.extend(members.iter().cloned()),
            None => {
                missing_presets.insert(id.clone());
            }
        }
    }

    // Report missing definitions even when an explicit override disables them.
    let missing_servers = enabled_servers
        .iter()
        .chain(&config.servers.disabled)
        .filter(|id| !server_ids.contains(*id))
        .cloned()
        .collect();
    for id in &config.servers.disabled {
        enabled_servers.remove(id);
    }

    McpSelection {
        enabled_servers,
        missing_presets,
        missing_servers,
    }
}

/// Checks installation for MCP selection, including the separate Antigravity CLI.
pub(crate) fn agent_installed_for_mcp(agent: &AgentInfo) -> bool {
    if agent.key != paths::Target::Antigravity.agent_key() {
        return agent.installed;
    }
    env::var_os("PATH").is_some_and(|path| {
        env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("agy"))
            .any(|binary| {
                fs::metadata(&binary).is_ok_and(|metadata| metadata.is_file())
                    && access(&binary, Access::EXEC_OK).is_ok()
            })
    })
}

/// Returns installed, enabled MCP targets with no project exclusion.
#[must_use]
pub fn eligible_agents<'a>(
    config: &AgentsConfig,
    agents: &'a [AgentInfo],
    supported_keys: &BTreeSet<String>,
) -> BTreeSet<&'a str> {
    agents
        .iter()
        .filter(|agent| {
            agent.enabled
                && supported_keys.contains(&agent.key)
                && !config.disabled.contains(&agent.key)
                && agent_installed_for_mcp(agent)
        })
        .map(|agent| agent.key.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{eligible_agents, resolve_selection};
    use crate::config::{AgentsConfig, McpConfig};
    use crate::skills_manager::AgentInfo;

    #[test]
    fn overlapping_presets_respect_exclusions_and_preserve_missing_ids() {
        let mut config = McpConfig::default();
        config.presets.enabled = vec!["alpha".into(), "beta".into(), "missing-preset".into()];
        config.servers.enabled = vec!["direct".into(), "missing-server".into()];
        config.servers.disabled = vec!["blocked".into(), "disabled-missing".into()];
        let presets = [
            ("alpha".into(), ["shared".into(), "blocked".into()].into()),
            ("beta".into(), ["shared".into(), "other".into()].into()),
        ]
        .into();
        let servers = [
            "shared".into(),
            "blocked".into(),
            "direct".into(),
            "other".into(),
        ]
        .into();

        let selection = resolve_selection(&config, &presets, &servers);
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
        assert_eq!(selection.missing_presets, ["missing-preset".into()].into());
        assert_eq!(
            selection.missing_servers,
            ["disabled-missing".into(), "missing-server".into()].into()
        );

        config.presets.enabled.retain(|id| id != "alpha");
        assert_eq!(resolve_selection(&config, &presets, &servers), selection);
    }

    #[test]
    fn agent_eligibility_uses_stable_key_and_accepts_canonical_skill_directory() {
        let canonical = AgentInfo {
            key: "canonical".into(),
            display_name: "Original name".into(),
            installed: true,
            enabled: true,
            skills_dir: None,
            project_relative_skills_dir: Some(".agents/skills".into()),
            is_custom: false,
            category: None,
        };
        let mut agents = [
            AgentInfo {
                key: "globally-disabled".into(),
                enabled: false,
                ..canonical.clone()
            },
            AgentInfo {
                key: "missing-install".into(),
                installed: false,
                ..canonical.clone()
            },
            AgentInfo {
                key: "unsupported".into(),
                ..canonical.clone()
            },
            canonical,
        ];
        let supported = [
            "canonical".into(),
            "globally-disabled".into(),
            "missing-install".into(),
        ]
        .into();
        let mut project = AgentsConfig::default();
        assert_eq!(
            eligible_agents(&project, &agents, &supported),
            ["canonical"].into()
        );

        agents[3].display_name = "New name".into();
        assert_eq!(
            eligible_agents(&project, &agents, &supported),
            ["canonical"].into()
        );

        project.disabled.push("canonical".into());
        assert!(eligible_agents(&project, &agents, &supported).is_empty());
    }
}
