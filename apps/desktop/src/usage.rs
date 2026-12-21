//! Read-only advisory usage summary across known recent projects.
//!
//! Reads only existing `.agent-env.toml` manifests from known recent project roots without
//! initializing folders, opening `Project` sessions, reconciling deployments, or probing servers.
//! Usage counts are selection evidence only and never authorize deletion.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use agent_env::ResourceKind;
use agent_env::project::Manifest;
use agent_env::registry::Registry;

use crate::ui::plural;

/// One recent project where a resource is effectively selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MatchingProject {
    pub(crate) root: PathBuf,
    pub(crate) label: String,
}

/// Read-only usage summary derived from known recent project manifests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UsageSummary {
    pub(crate) checked_projects: usize,
    pub(crate) skipped_missing: usize,
    pub(crate) unreadable: usize,
    by_resource: BTreeMap<(ResourceKind, String), Vec<MatchingProject>>,
}

impl UsageSummary {
    /// Returns deduplicated recent projects selecting `(kind, id)`.
    pub(crate) fn projects_for(&self, kind: ResourceKind, id: &str) -> &[MatchingProject] {
        self.by_resource
            .get(&(kind, id.to_owned()))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether any recent project could not be read (missing manifest or parse error).
    pub(crate) fn has_unknown(&self) -> bool {
        self.skipped_missing > 0 || self.unreadable > 0
    }

    /// Advisory selection-evidence label distinguishing unknown from zero.
    pub(crate) fn label(&self, kind: ResourceKind, id: &str) -> String {
        let count = self.projects_for(kind, id).len();
        if count == 0 && self.has_unknown() {
            return format!(
                "Usage unknown ({} skipped/unreadable)",
                self.skipped_missing + self.unreadable
            );
        }
        let base = format!(
            "Enabled in {} recent {}",
            count,
            if count == 1 { "project" } else { "projects" }
        );
        if self.has_unknown() {
            format!(
                "{base} ({} skipped/unreadable)",
                self.skipped_missing + self.unreadable
            )
        } else {
            base
        }
    }

    /// Short explanatory note making clear that counts are advisory selection evidence only.
    pub(crate) fn advisory_note(&self) -> String {
        let mut parts = vec![format!(
            "Selection evidence from {} checked recent {}.",
            self.checked_projects,
            if self.checked_projects == 1 {
                "project"
            } else {
                "projects"
            }
        )];
        if self.skipped_missing > 0 {
            parts.push(format!(
                "{} without a manifest skipped.",
                plural(self.skipped_missing, "project", "projects")
            ));
        }
        if self.unreadable > 0 {
            parts.push(format!(
                "{} unreadable.",
                plural(self.unreadable, "manifest", "manifests")
            ));
        }
        parts.join(" ")
    }
}

/// Snapshot-versioned cache for off-thread recent-project usage scans.
#[derive(Clone, Debug, Default)]
pub(crate) struct UsageCache {
    generation: u64,
    loaded_generation: Option<u64>,
    pub(crate) summary: UsageSummary,
}

impl UsageCache {
    /// Invalidates cached usage after changes to recents, selections, or registry.
    pub(crate) fn invalidate(&mut self) {
        self.generation += 1;
        self.loaded_generation = None;
    }

    /// Starts a new scan generation if the current generation has not been loaded yet.
    pub(crate) fn begin_scan(&mut self) -> Option<u64> {
        if self.loaded_generation == Some(self.generation) {
            return None;
        }
        self.generation += 1;
        Some(self.generation)
    }

    /// Commits a background scan result only if it matches the latest generation.
    pub(crate) fn finish_scan(&mut self, generation: u64, summary: UsageSummary) -> bool {
        if generation != self.generation {
            return false;
        }
        self.summary = summary;
        self.loaded_generation = Some(generation);
        true
    }
}

/// Returns registry presets referencing `(kind, id)` as `(preset_id, preset_name)`.
pub(crate) fn registry_preset_references(
    registry: Option<&Registry>,
    kind: ResourceKind,
    id: &str,
) -> Vec<(String, String)> {
    let Some(reg) = registry else {
        return Vec::new();
    };
    let mut refs = Vec::new();
    for (preset_id, preset) in &reg.presets {
        let included = match kind {
            ResourceKind::Skill => preset.skills.contains(id),
            ResourceKind::McpServer => preset.mcps.contains(id),
            ResourceKind::Preset => false,
        };
        if included {
            refs.push((preset_id.clone(), preset.name.trim().to_owned()));
        }
    }
    refs.sort_by(|a, b| a.1.cmp(&b.1));
    refs
}

/// Scans known recent project roots read-only without initializing or opening `Project` sessions.
pub(crate) fn scan_recent_usage(roots: &[PathBuf], registry: Option<&Registry>) -> UsageSummary {
    let empty_registry = Registry::default();
    let reg = registry.unwrap_or(&empty_registry);

    let mut seen_roots = BTreeSet::new();
    let mut summary = UsageSummary::default();

    for raw_root in roots {
        let dedup_key = std::fs::canonicalize(raw_root).unwrap_or_else(|_| raw_root.clone());
        if !seen_roots.insert(dedup_key.clone()) {
            continue;
        }

        match Manifest::exists_in(&dedup_key) {
            Ok(false) => {
                summary.skipped_missing += 1;
                continue;
            }
            Err(_) => {
                summary.unreadable += 1;
                continue;
            }
            Ok(true) => {}
        }

        let manifest = match Manifest::load(&dedup_key) {
            Ok(Some(manifest)) => manifest,
            Ok(None) => {
                summary.skipped_missing += 1;
                continue;
            }
            Err(_) => {
                summary.unreadable += 1;
                continue;
            }
        };

        summary.checked_projects += 1;
        let project = MatchingProject {
            label: folder_label(&dedup_key),
            root: dedup_key,
        };

        // Presets enabled in this manifest.
        for preset_name in manifest.presets.keys() {
            summary
                .by_resource
                .entry((ResourceKind::Preset, preset_name.clone()))
                .or_default()
                .push(project.clone());
        }

        // Skills: direct enabled + saved preset skills minus explicit exclusions.
        let mut enabled_skills = BTreeSet::new();
        for (skill, entry) in &manifest.skills.0 {
            if entry.enabled {
                enabled_skills.insert(skill.clone());
            }
        }
        for saved in manifest.presets.values() {
            enabled_skills.extend(saved.skills.iter().cloned());
        }
        for (skill, entry) in &manifest.skills.0 {
            if !entry.enabled {
                enabled_skills.remove(skill);
            }
        }
        for skill in enabled_skills {
            summary
                .by_resource
                .entry((ResourceKind::Skill, skill))
                .or_default()
                .push(project.clone());
        }

        // MCP servers: reuse Manifest::mcp_selection rules (direct + saved presets - exclusions).
        let mcp_selection = manifest.mcp_selection(reg);
        for server_id in mcp_selection.enabled_servers {
            summary
                .by_resource
                .entry((ResourceKind::McpServer, server_id))
                .or_default()
                .push(project.clone());
        }
    }

    summary
}

fn folder_label(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_recent_manifests_read_only_deduplicates_roots_and_respects_exclusions() {
        let tmp = tempfile::tempdir().unwrap();
        let proj_a = tmp.path().join("proj-a");
        let proj_missing = tmp.path().join("proj-missing");
        let proj_broken = tmp.path().join("proj-broken");
        std::fs::create_dir_all(&proj_a).unwrap();
        std::fs::create_dir_all(&proj_missing).unwrap();
        std::fs::create_dir_all(&proj_broken).unwrap();

        std::fs::write(
            Manifest::path_in(&proj_a),
            r#"
version = 1
[presets.Research]
skills = ["keep", "excluded-skill"]
mcps = ["lookup", "excluded-mcp"]

[skills]
direct-skill = true
excluded-skill = false

[mcps]
excluded-mcp = false
"#,
        )
        .unwrap();
        std::fs::write(Manifest::path_in(&proj_broken), "not valid toml = [").unwrap();

        // Pass proj_a twice (duplicate root) + missing manifest + broken manifest.
        let summary = scan_recent_usage(
            &[proj_a.clone(), proj_a, proj_missing.clone(), proj_broken],
            None,
        );

        assert_eq!(summary.checked_projects, 1);
        assert_eq!(summary.skipped_missing, 1);
        assert_eq!(summary.unreadable, 1);
        assert!(summary.has_unknown());

        // Missing manifest was NOT created (strictly read-only).
        assert!(!Manifest::path_in(&proj_missing).exists());

        // Direct + preset members counted once despite duplicate root.
        assert_eq!(summary.projects_for(ResourceKind::Skill, "keep").len(), 1);
        assert_eq!(
            summary
                .projects_for(ResourceKind::Skill, "direct-skill")
                .len(),
            1
        );
        assert_eq!(
            summary
                .projects_for(ResourceKind::McpServer, "lookup")
                .len(),
            1
        );
        assert_eq!(
            summary.projects_for(ResourceKind::Preset, "Research").len(),
            1
        );

        // Explicit exclusions are respected.
        assert!(
            summary
                .projects_for(ResourceKind::Skill, "excluded-skill")
                .is_empty()
        );
        assert!(
            summary
                .projects_for(ResourceKind::McpServer, "excluded-mcp")
                .is_empty()
        );

        // Unknown is distinguished from zero when skipped/unreadable manifests exist.
        assert!(
            summary
                .label(ResourceKind::Skill, "never-used")
                .starts_with("Usage unknown")
        );
        assert!(
            summary
                .label(ResourceKind::Skill, "keep")
                .starts_with("Enabled in 1 recent project")
        );
    }

    #[test]
    fn usage_cache_ignores_late_results_for_stale_snapshots() {
        let mut cache = UsageCache::default();
        let gen1 = cache.begin_scan().expect("first scan should start");
        cache.invalidate();
        let gen2 = cache.begin_scan().expect("second scan should start");
        assert_ne!(gen1, gen2);

        // Late result for gen1 is ignored.
        assert!(!cache.finish_scan(gen1, UsageSummary::default()));
        // Matching result for gen2 is accepted.
        let s = UsageSummary {
            checked_projects: 2,
            ..UsageSummary::default()
        };
        assert!(cache.finish_scan(gen2, s));
        assert_eq!(cache.summary.checked_projects, 2);
        // Subsequent begin_scan is a no-op until invalidated.
        assert!(cache.begin_scan().is_none());
    }
}
