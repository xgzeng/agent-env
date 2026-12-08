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

use crate::config::ToggleMap;
use crate::skills_manager::AgentInfo;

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

/// Resolves known preset members and direct selections, then applies server exclusions.
///
/// Keys in `presets_cfg` are matched against human-readable preset keys in `preset_members`.
/// Keys that belong to `known_skill_presets` are treated as skill-only presets rather than
/// missing MCP presets. Keys in `mcps_cfg` are mapped through `server_key_to_id` (human-readable
/// name or registry ID -> internal server ID).
#[must_use]
pub fn resolve_selection(
    presets_cfg: &ToggleMap,
    mcps_cfg: &ToggleMap,
    preset_members: &BTreeMap<String, BTreeSet<String>>,
    server_ids: &BTreeSet<String>,
    server_key_to_id: &BTreeMap<String, String>,
    known_skill_presets: &BTreeSet<String>,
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
            None if !known_skill_presets.contains(key) => {
                missing_presets.insert(key.to_owned());
            }
            None => {}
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
    config: &ToggleMap,
    agents: &'a [AgentInfo],
    supported_keys: &BTreeSet<String>,
) -> BTreeSet<&'a str> {
    agents
        .iter()
        .filter(|agent| {
            agent.enabled
                && supported_keys.contains(&agent.key)
                && !config.is_disabled(&agent.key)
                && agent_installed_for_mcp(agent)
        })
        .map(|agent| agent.key.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{eligible_agents, resolve_selection};
    use crate::config::ToggleMap;
    use crate::skills_manager::AgentInfo;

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
        let skill_presets = BTreeSet::from(["skill-only".into()]);

        let selection = resolve_selection(
            &presets_cfg,
            &mcps_cfg,
            &presets,
            &servers,
            &server_key_to_id,
            &skill_presets,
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
                &skill_presets,
            ),
            selection
        );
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
        let mut project = ToggleMap::default();
        assert_eq!(
            eligible_agents(&project, &agents, &supported),
            ["canonical"].into()
        );

        agents[3].display_name = "New name".into();
        assert_eq!(
            eligible_agents(&project, &agents, &supported),
            ["canonical"].into()
        );

        project.disable("canonical");
        assert!(eligible_agents(&project, &agents, &supported).is_empty());
    }
}
