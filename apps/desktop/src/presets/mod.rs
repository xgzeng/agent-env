//! Desktop Presets overview page, Skills Manager import dialog, and unified Preset detail editor.

mod detail;
mod import_dialog;
mod overview;

use agent_env::preset::Preset;
use agent_env::registry::Registry;

pub(crate) use detail::{page as detail_page, project_preset_page};
pub(crate) use import_dialog::{ImportSession, dialog_view as import_dialog, open as open_import};
pub(crate) use overview::page as overview_page;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum CompositionFilter {
    #[default]
    All,
    Combined,
    SkillsOnly,
    McpsOnly,
    Empty,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    pub query: String,
    pub composition: CompositionFilter,
    members: detail::MemberFilter,
}

impl Filter {
    pub(crate) fn is_active(&self) -> bool {
        !self.query.trim().is_empty() || self.composition != CompositionFilter::All
    }

    pub(crate) fn matches(&self, preset: &Preset, registry: &Registry) -> bool {
        let has_skills = !preset.skills.is_empty();
        let has_mcps = !preset.mcps.is_empty();
        let composition_ok = match self.composition {
            CompositionFilter::All => true,
            CompositionFilter::Combined => has_skills && has_mcps,
            CompositionFilter::SkillsOnly => has_skills && !has_mcps,
            CompositionFilter::McpsOnly => !has_skills && has_mcps,
            CompositionFilter::Empty => !has_skills && !has_mcps,
        };
        if !composition_ok {
            return false;
        }
        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        preset.name.to_lowercase().contains(&query)
            || preset
                .description
                .as_deref()
                .is_some_and(|d| d.to_lowercase().contains(&query))
            || preset
                .skills
                .iter()
                .any(|skill| skill.to_lowercase().contains(&query))
            || preset.mcps.iter().any(|server_id| {
                server_id.to_lowercase().contains(&query)
                    || registry
                        .mcp_servers
                        .get(server_id)
                        .is_some_and(|server| server.name.to_lowercase().contains(&query))
            })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use agent_env::mcp::{Connection, McpServer};
    use agent_env::preset::Preset;
    use agent_env::registry::Registry;

    use super::*;

    fn fixture_registry() -> Registry {
        let mut reg = Registry::default();
        reg.mcp_servers.insert(
            "srv-1".into(),
            McpServer {
                name: "local-search".into(),
                description: None,
                connection: Connection::Stdio {
                    command: "search".into(),
                    args: vec![],
                    env: Default::default(),
                },
            },
        );
        reg
    }

    fn preset(name: &str, desc: Option<&str>, skills: &[&str], mcps: &[&str]) -> Preset {
        Preset {
            name: name.into(),
            description: desc.map(str::to_owned),
            skills: skills
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<BTreeSet<_>>(),
            mcps: mcps
                .iter()
                .map(|m| (*m).to_owned())
                .collect::<BTreeSet<_>>(),
        }
    }

    #[test]
    fn filter_matches_composition_and_member_queries() {
        let reg = fixture_registry();
        let combined = preset("Rust", Some("Core toolchain"), &["rust-best"], &["srv-1"]);
        let skills_only = preset("Writing", None, &["de-slopify"], &[]);
        let mcps_only = preset("Tools", None, &[], &["srv-1"]);
        let empty = preset("Draft", None, &[], &[]);

        let by_comp = |composition| Filter {
            query: String::new(),
            composition,
            ..Default::default()
        };
        assert!(by_comp(CompositionFilter::All).matches(&combined, &reg));
        assert!(by_comp(CompositionFilter::Combined).matches(&combined, &reg));
        assert!(!by_comp(CompositionFilter::Combined).matches(&skills_only, &reg));
        assert!(by_comp(CompositionFilter::SkillsOnly).matches(&skills_only, &reg));
        assert!(by_comp(CompositionFilter::McpsOnly).matches(&mcps_only, &reg));
        assert!(by_comp(CompositionFilter::Empty).matches(&empty, &reg));
        assert!(!by_comp(CompositionFilter::Empty).matches(&mcps_only, &reg));

        let by_query = |q: &str| Filter {
            query: q.into(),
            composition: CompositionFilter::All,
            ..Default::default()
        };
        assert!(by_query("toolchain").matches(&combined, &reg));
        assert!(by_query("rust-best").matches(&combined, &reg));
        assert!(by_query("local-search").matches(&combined, &reg));
        assert!(by_query("srv-1").matches(&mcps_only, &reg));
        assert!(!by_query("local search").matches(&skills_only, &reg));
    }
}
