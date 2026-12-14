//! Library row facts shared by the interactive project views.
use std::collections::{BTreeMap, BTreeSet};

use crate::config::Manifest;
use crate::engine::{MutationIntent, ProjectState, SkillStatus};
use crate::mcp::{
    plan::{DeploymentStatus, Plan},
    registry::{Registry, RegistryLoad},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Preset,
    Skill,
    McpServer,
}

impl Kind {
    #[must_use]
    pub const fn is_preset(self) -> bool {
        matches!(self, Self::Preset)
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Preset => "Preset",
            Self::Skill => "Skill",
            Self::McpServer => "MCP server",
        }
    }
}

/// Members and registry identity for a unified [`Kind::Preset`] row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PresetData {
    /// Registry table key (`[presets.<id>]`) when defined in `registry.toml`.
    pub registry_id: Option<String>,
    /// Skill names included in this preset.
    pub skills: BTreeSet<String>,
    /// MCP server IDs included in this preset.
    pub mcps: BTreeSet<String>,
}

impl PresetData {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.skills.is_empty() && self.mcps.is_empty()
    }

    #[must_use]
    pub fn contains_member(&self, kind: Kind, id: &str) -> bool {
        match kind {
            Kind::Skill => self.skills.contains(id),
            Kind::McpServer => self.mcps.contains(id),
            Kind::Preset => false,
        }
    }

    /// Returns `(selected, total)` across both skill and MCP server members.
    #[must_use]
    pub fn member_counts(&self, rows: &Rows) -> (usize, usize) {
        let count_selected = |kind: Kind, ids: &BTreeSet<String>| {
            ids.iter()
                .filter(|id| {
                    rows.get(&kind)
                        .and_then(|items| items.get(*id))
                        .is_some_and(|item| item.draft.enabled)
                })
                .count()
        };
        let selected =
            count_selected(Kind::Skill, &self.skills) + count_selected(Kind::McpServer, &self.mcps);
        let total = self.skills.len() + self.mcps.len();
        (selected, total)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub enabled: bool,
    pub direct: bool,
    pub disabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusFilter {
    All,
    ProjectEnabled,
    DriftedOrNeedRepair,
    Global,
    Available,
}

impl StatusFilter {
    /// Ordered status filter options shown in interactive selectors.
    pub const OPTIONS: [Self; 5] = [
        Self::All,
        Self::ProjectEnabled,
        Self::DriftedOrNeedRepair,
        Self::Global,
        Self::Available,
    ];

    /// Returns the zero-based index of this filter in [`Self::OPTIONS`].
    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }

    /// Moves the highlighted filter by `delta`, clamped to [`Self::OPTIONS`].
    #[must_use]
    pub fn move_highlight(self, delta: isize) -> Self {
        Self::OPTIONS[self
            .index()
            .saturating_add_signed(delta)
            .min(Self::OPTIONS.len() - 1)]
    }

    /// Returns the human-readable label for this status filter.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::ProjectEnabled => "Project Enabled",
            Self::DriftedOrNeedRepair => "Drifted / NeedRepair",
            Self::Global => "Global",
            Self::Available => "Available",
        }
    }
}

/// Observed state for one server on one native client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetStatus {
    Deployed,
    NeedsRepair,
    Unsupported,
    Conflict,
    Unknown,
}

impl TargetStatus {
    /// Returns the human-readable status label shared by CLI, TUI, and desktop views.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Deployed => "Deployed",
            Self::Unknown => "Status unknown",
            Self::Unsupported => "Unsupported",
            Self::Conflict => "Conflict",
            Self::NeedsRepair => "Needs repair",
        }
    }
}

fn target_statuses(
    plan: Option<&Plan>,
    id: &str,
    selected: bool,
) -> BTreeMap<&'static str, TargetStatus> {
    let mut results = BTreeMap::new();
    let Some(plan) = plan else { return results };
    if selected {
        results.extend(
            plan.eligible_targets
                .iter()
                .map(|agent| (*agent, TargetStatus::Unknown)),
        );
    }
    for file in &plan.files {
        let status = match file.statuses.get(id) {
            Some(DeploymentStatus::RecoveryConflict | DeploymentStatus::UnmanagedConflict) => {
                TargetStatus::Conflict
            }
            Some(DeploymentStatus::UnsupportedMapping) => TargetStatus::Unsupported,
            Some(DeploymentStatus::MissingDefinition | DeploymentStatus::UnresolvedPreset) => {
                TargetStatus::NeedsRepair
            }
            _ if file.actions.iter().any(|a| a.server == id) => TargetStatus::NeedsRepair,
            Some(DeploymentStatus::InSync) => TargetStatus::Deployed,
            None => continue,
        };
        results.insert(file.agent, status);
    }
    results
}

#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub description: Option<String>,
    pub saved: Selection,
    pub draft: Selection,
    pub defined: bool,
    pub registry_unavailable: bool,
    pub editable: bool,
    pub global: bool,
    pub repair: bool,
    pub pending: bool,
    pub links_changed: bool,
    pub targets: BTreeMap<&'static str, TargetStatus>,
    pub saved_skill_status: Option<SkillStatus>,
    pub preset: Option<PresetData>,
}

impl Row {
    /// Whether this item can reconcile its saved deployment on demand.
    pub fn can_sync(&self) -> bool {
        self.editable && self.defined && (self.saved.enabled || self.repair)
    }

    pub fn status(&self, kind: Kind, rows: &Rows) -> String {
        if self.pending {
            return "Pending".into();
        }
        if !self.editable {
            return "Unmanaged".into();
        }
        if self.registry_unavailable {
            return "Registry unavailable".into();
        }
        if !self.defined {
            return "Missing".into();
        }
        if kind.is_preset() {
            if self.repair {
                return "Needs repair".into();
            }
            let (selected, total) = self
                .preset
                .as_ref()
                .map_or((0, 0), |preset| preset.member_counts(rows));
            return format!("{selected}/{total}");
        }
        if let Some(first) = self.targets.values().next() {
            if self.targets.values().any(|value| value != first) {
                return "Mixed".into();
            }
            return first.label().into();
        }
        match self.saved_skill_status.as_ref() {
            Some(SkillStatus::EnabledInSync) => "Deployed",
            Some(SkillStatus::EnabledModified) => "Modified",
            Some(SkillStatus::EnabledOutdated) => "Outdated",
            Some(SkillStatus::ConflictUnmanaged) => "Conflict",
            _ if self.repair => "Needs repair",
            _ if self.draft.disabled => "Disabled override",
            _ if self.global => "Global",
            _ if kind == Kind::McpServer && self.draft.enabled => "No eligible target",
            _ => "Available",
        }
        .into()
    }

    pub fn matches(&self, filter: StatusFilter) -> bool {
        match filter {
            StatusFilter::All => true,
            StatusFilter::ProjectEnabled => self.draft.enabled,
            StatusFilter::DriftedOrNeedRepair => self.repair,
            StatusFilter::Global => self.global,
            StatusFilter::Available => {
                self.defined && self.editable && !self.draft.enabled && !self.draft.disabled
            }
        }
    }
}

pub type Rows = BTreeMap<Kind, BTreeMap<String, Row>>;

#[derive(Clone, Copy)]
pub struct Snapshot<'a> {
    pub manifest: &'a Manifest,
    pub state: &'a ProjectState,
}

impl Snapshot<'_> {
    fn selection(
        &self,
        kind: Kind,
        id: &str,
        selection: &crate::mcp::McpSelection,
        registry: &Registry,
    ) -> Selection {
        let m = self.manifest;
        let (direct, disabled, enabled) = match kind {
            Kind::Skill => (
                m.skills.is_enabled(id),
                m.skills.is_disabled(id),
                self.state.effective_enabled.contains(id),
            ),
            Kind::McpServer => {
                let key = registry.server_key(id);
                (
                    m.mcps.is_enabled(key) || m.mcps.is_enabled(id),
                    selection.disabled_servers.contains(id),
                    selection.enabled_servers.contains(id),
                )
            }
            Kind::Preset => {
                let enabled = if let Some((reg_id, preset)) = registry.find_preset(id) {
                    m.presets.is_enabled(preset.name.trim()) || m.presets.is_enabled(reg_id)
                } else {
                    m.presets.is_enabled(id)
                };
                (enabled, false, enabled)
            }
        };
        Selection {
            enabled,
            direct,
            disabled,
        }
    }
}

fn collect_updates<'a>(edits: &'a [MutationIntent], updates: &mut BTreeSet<&'a str>) {
    for edit in edits {
        match edit {
            MutationIntent::Batch(children) => collect_updates(children, updates),
            MutationIntent::UpdateSkills(names) => updates.extend(names.iter().map(String::as_str)),
            _ => {}
        }
    }
}

struct RowSpec<'a> {
    kind: Kind,
    id: &'a str,
    display: Option<&'a str>,
    description: Option<&'a str>,
    defined: bool,
    repair: bool,
    preset: Option<PresetData>,
}

struct RowBuilder<'a> {
    registry: &'a Registry,
    registry_unavailable: bool,
    saved: Snapshot<'a>,
    draft: Snapshot<'a>,
    saved_mcp: Option<&'a Plan>,
    before: crate::mcp::McpSelection,
    after: crate::mcp::McpSelection,
    updates: BTreeSet<&'a str>,
    empty_links: BTreeSet<String>,
    rows: Rows,
}

impl<'a> RowBuilder<'a> {
    fn new(
        registry: &'a Registry,
        registry_unavailable: bool,
        saved: Snapshot<'a>,
        draft: Snapshot<'a>,
        saved_mcp: Option<&'a Plan>,
        edits: &'a [MutationIntent],
    ) -> Self {
        let mut updates = BTreeSet::new();
        collect_updates(edits, &mut updates);
        let before = registry.selection(saved.manifest);
        let after = registry.selection(draft.manifest);
        Self {
            registry,
            registry_unavailable,
            saved,
            draft,
            saved_mcp,
            before,
            after,
            updates,
            empty_links: BTreeSet::new(),
            rows: Rows::new(),
        }
    }

    fn insert(&mut self, spec: RowSpec<'_>) {
        let old = self
            .saved
            .selection(spec.kind, spec.id, &self.before, self.registry);
        let new = self
            .draft
            .selection(spec.kind, spec.id, &self.after, self.registry);
        let skill = self
            .draft
            .state
            .skills
            .get(spec.id)
            .filter(|_| spec.kind == Kind::Skill);
        let old_skill = self
            .saved
            .state
            .skills
            .get(spec.id)
            .filter(|_| spec.kind == Kind::Skill);
        let links_changed = old_skill.map_or(&self.empty_links, |s| &s.desired_links)
            != skill.map_or(&self.empty_links, |s| &s.desired_links);
        let targets = if spec.kind == Kind::McpServer {
            target_statuses(self.saved_mcp, spec.id, old.enabled && spec.defined)
        } else {
            BTreeMap::new()
        };
        let repair = spec.repair
            || targets
                .values()
                .any(|status| *status != TargetStatus::Deployed);
        self.rows.entry(spec.kind).or_default().insert(
            spec.id.to_owned(),
            Row {
                label: spec.display.unwrap_or(spec.id).to_owned(),
                description: spec
                    .description
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned),
                saved: old,
                draft: new,
                defined: spec.defined,
                registry_unavailable: self.registry_unavailable
                    && matches!(spec.kind, Kind::Preset | Kind::McpServer),
                editable: skill.is_none_or(|s| s.status != SkillStatus::Unmanaged),
                global: skill.is_some_and(|s| s.is_global),
                repair,
                targets,
                saved_skill_status: old_skill.map(|s| s.status.clone()),
                links_changed,
                pending: old != new
                    || links_changed
                    || (spec.kind == Kind::Skill && self.updates.contains(spec.id)),
                preset: spec.preset,
            },
        );
    }

    fn add_skills(&mut self) {
        let saved_only = self
            .saved
            .state
            .skills
            .iter()
            .filter(|(id, _)| !self.draft.state.skills.contains_key(*id));
        for (id, skill) in self.draft.state.skills.iter().chain(saved_only) {
            let repair = self.saved.state.skills.get(id).is_some_and(|s| {
                s.status.is_drifted_or_repair()
                    || (s.catalog_entry.is_none() && self.saved.manifest.skills.is_disabled(id))
            });
            self.insert(RowSpec {
                kind: Kind::Skill,
                id,
                display: None,
                description: skill
                    .catalog_entry
                    .as_ref()
                    .and_then(|entry| entry.description.as_deref()),
                defined: skill.catalog_entry.is_some(),
                repair,
                preset: None,
            });
        }
    }

    fn add_mcp_servers(&mut self) {
        let ids: BTreeSet<String> = self
            .registry
            .servers
            .keys()
            .chain(&self.after.missing_servers)
            .chain(&self.before.missing_servers)
            .chain(self.registry.presets.values().flat_map(|p| &p.mcps))
            .cloned()
            .collect();
        for id in &ids {
            let server = self.registry.servers.get(id);
            self.insert(RowSpec {
                kind: Kind::McpServer,
                id,
                display: server.and_then(|s| s.name.as_deref()),
                description: server.and_then(|s| s.description.as_deref()),
                defined: server.is_some(),
                repair: !self.registry_unavailable && server.is_none(),
                preset: None,
            });
        }
    }

    fn add_presets(&mut self) {
        for (reg_id, preset) in &self.registry.presets {
            let key = preset.name.trim();
            self.insert(RowSpec {
                kind: Kind::Preset,
                id: key,
                display: Some(key),
                description: preset.description.as_deref(),
                defined: true,
                repair: false,
                preset: Some(PresetData {
                    registry_id: Some(reg_id.clone()),
                    skills: preset.skills.clone(),
                    mcps: preset.mcps.clone(),
                }),
            });
        }

        let missing_keys: BTreeSet<String> = self
            .draft
            .state
            .missing_presets
            .iter()
            .chain(&self.saved.state.missing_presets)
            .chain(&self.after.missing_presets)
            .chain(&self.before.missing_presets)
            .cloned()
            .collect();
        for key in &missing_keys {
            if self.registry.find_preset(key).is_some() {
                continue;
            }
            let saved_missing = self.saved.state.missing_presets.contains(key)
                || self.before.missing_presets.contains(key);
            self.insert(RowSpec {
                kind: Kind::Preset,
                id: key,
                display: None,
                description: None,
                defined: false,
                repair: !self.registry_unavailable && saved_missing,
                preset: Some(PresetData::default()),
            });
        }
    }

    fn propagate_preset_repair(&mut self) {
        let drifted_skills: BTreeSet<_> = self
            .rows
            .get(&Kind::Skill)
            .into_iter()
            .flatten()
            .filter(|(_, row)| row.repair)
            .map(|(id, _)| id.clone())
            .collect();
        let drifted_mcps: BTreeSet<_> = self
            .rows
            .get(&Kind::McpServer)
            .into_iter()
            .flatten()
            .filter(|(_, row)| row.repair)
            .map(|(id, _)| id.clone())
            .collect();
        for row in self
            .rows
            .get_mut(&Kind::Preset)
            .into_iter()
            .flat_map(BTreeMap::values_mut)
        {
            if let Some(preset) = &row.preset {
                row.repair |= !preset.skills.is_disjoint(&drifted_skills)
                    || !preset.mcps.is_disjoint(&drifted_mcps);
            }
        }
    }
}

/// Build from existing snapshots. Only the saved MCP plan contributes deployment drift.
pub fn rows(
    registry: Option<&RegistryLoad>,
    saved: Snapshot<'_>,
    draft: Snapshot<'_>,
    saved_mcp: Option<&Plan>,
    edits: &[MutationIntent],
) -> Rows {
    let empty = Registry::default();
    let (registry, registry_unavailable) = match registry {
        Some(RegistryLoad::Loaded(registry)) => (registry, false),
        Some(RegistryLoad::Absent) => (&empty, false),
        Some(RegistryLoad::Failed(_)) | None => (&empty, true),
    };
    let mut builder = RowBuilder::new(
        registry,
        registry_unavailable,
        saved,
        draft,
        saved_mcp,
        edits,
    );
    builder.add_skills();
    builder.add_mcp_servers();
    builder.add_presets();
    builder.propagate_preset_repair();
    builder.rows
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;

    use tempfile::TempDir;

    use crate::config::Manifest;
    use crate::engine::evaluate_project;
    use crate::ledger::StateLedger;
    use crate::mcp::registry::{Connection, Preset, Registry, RegistryLoad, Server};
    use crate::skills_manager::{Catalog, SkillInfo};

    use super::{Kind, Snapshot, rows};

    fn fixture_registry() -> Registry {
        let mut servers = BTreeMap::new();
        servers.insert(
            "docs".into(),
            Server {
                name: Some("Docs".into()),
                description: None,
                connection: Connection::Http {
                    url: "https://example.org/mcp".into(),
                    header_env: BTreeMap::new(),
                    bearer_token_env_var: None,
                },
            },
        );
        let mut presets = BTreeMap::new();
        presets.insert(
            "rust_kit".into(),
            Preset {
                name: "Rust".into(),
                description: Some("Rust bundle".into()),
                skills: BTreeSet::from(["rust-best".into(), "rust-review".into()]),
                mcps: BTreeSet::from(["docs".into()]),
            },
        );
        let mut registry = Registry::default();
        registry.servers = servers;
        registry.presets = presets;
        registry
    }

    #[test]
    fn unified_preset_row_tracks_combined_members_and_registry_states() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        let lib = tmp.path().join("lib");
        fs::create_dir_all(&proj).unwrap();
        for name in ["rust-best", "rust-review"] {
            let dir = lib.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("SKILL.md"), format!("# {name}\n")).unwrap();
        }
        let catalog = Catalog {
            installed_agents: BTreeSet::from(["codex".into()]),
            skills: ["rust-best", "rust-review"]
                .into_iter()
                .map(|name| SkillInfo {
                    id: format!("id-{name}"),
                    name: name.into(),
                    description: None,
                    path: lib.join(name),
                    enabled: true,
                    tags: vec![],
                    source_type: None,
                    source_ref: None,
                    deployed_to: vec![],
                })
                .collect(),
        };
        let registry = fixture_registry();
        let mut manifest = Manifest::default();
        manifest.presets.enable("Rust");
        manifest.skills.disable("rust-review");
        let ledger = StateLedger::default();
        let state = evaluate_project(&proj, &catalog, Some(&registry), &manifest, &ledger).unwrap();
        let snap = Snapshot {
            manifest: &manifest,
            state: &state,
        };

        let load = RegistryLoad::Loaded(registry);
        let built = rows(Some(&load), snap, snap, None, &[]);
        let preset_row = &built[&Kind::Preset]["Rust"];
        assert!(preset_row.defined);
        assert!(preset_row.draft.enabled);
        let data = preset_row.preset.as_ref().unwrap();
        assert_eq!(data.registry_id.as_deref(), Some("rust_kit"));
        assert_eq!(data.member_counts(&built), (2, 3));
        // rust-best is MissingCanonicalDir so repair propagates up to the preset.
        assert!(preset_row.repair);
        assert_eq!(preset_row.status(Kind::Preset, &built), "Needs repair");

        // Absent registry reports Missing, whereas Failed reports Registry unavailable.
        let state_no_reg = evaluate_project(&proj, &catalog, None, &manifest, &ledger).unwrap();
        let snap_no_reg = Snapshot {
            manifest: &manifest,
            state: &state_no_reg,
        };
        let absent_rows = rows(
            Some(&RegistryLoad::Absent),
            snap_no_reg,
            snap_no_reg,
            None,
            &[],
        );
        assert_eq!(
            absent_rows[&Kind::Preset]["Rust"].status(Kind::Preset, &absent_rows),
            "Missing"
        );
        let failed = RegistryLoad::Failed("broken".into());
        let failed_rows = rows(Some(&failed), snap_no_reg, snap_no_reg, None, &[]);
        assert_eq!(
            failed_rows[&Kind::Preset]["Rust"].status(Kind::Preset, &failed_rows),
            "Registry unavailable"
        );
    }
}
