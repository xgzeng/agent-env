//! Project item facts shared by the interactive project views.
use std::collections::{BTreeMap, BTreeSet};

use crate::project::manifest::Manifest;
use crate::project::mcp::plan::{DeploymentStatus, Plan};
use crate::project::{ProjectState, SkillStatus};
use crate::registry::{Registry, RegistryLoad};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ItemKind {
    Preset,
    Skill,
    McpServer,
}

impl ItemKind {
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

/// Members and registry identity for a unified [`ItemKind::Preset`] row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PresetData {
    /// Registry table key (`[presets.<name>]`) when defined in `presets.toml`.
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
    pub fn contains_member(&self, kind: ItemKind, id: &str) -> bool {
        match kind {
            ItemKind::Skill => self.skills.contains(id),
            ItemKind::McpServer => self.mcps.contains(id),
            ItemKind::Preset => false,
        }
    }

    /// Returns `(selected, total)` across both skill and MCP server members.
    #[must_use]
    pub fn member_counts(&self, rows: &ProjectItems) -> (usize, usize) {
        let count_selected = |kind: ItemKind, ids: &BTreeSet<String>| {
            ids.iter()
                .filter(|id| {
                    rows.get(&kind)
                        .and_then(|items| items.get(*id))
                        .is_some_and(|item| item.selection.enabled)
                })
                .count()
        };
        let selected = count_selected(ItemKind::Skill, &self.skills)
            + count_selected(ItemKind::McpServer, &self.mcps);
        let total = self.skills.len() + self.mcps.len();
        (selected, total)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemSelection {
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
            Some(
                DeploymentStatus::MissingDefinition
                | DeploymentStatus::UnresolvedPreset
                | DeploymentStatus::ConfirmationRequired,
            ) => TargetStatus::NeedsRepair,
            _ if file.actions.iter().any(|a| a.server == id) => TargetStatus::NeedsRepair,
            Some(DeploymentStatus::InSync) => TargetStatus::Deployed,
            None => continue,
        };
        results.insert(file.agent, status);
    }
    results
}

#[derive(Debug, PartialEq, Eq)]
pub struct ProjectItem {
    pub label: String,
    pub description: Option<String>,
    pub selection: ItemSelection,
    pub defined: bool,
    pub registry_unavailable: bool,
    pub editable: bool,
    pub global: bool,
    pub repair: bool,
    pub targets: BTreeMap<&'static str, TargetStatus>,
    pub skill_status: Option<SkillStatus>,
    pub preset: Option<PresetData>,
}

impl ProjectItem {
    /// Whether this item can reconcile its saved deployment on demand.
    pub fn can_sync(&self) -> bool {
        self.editable && self.defined && (self.selection.enabled || self.repair)
    }

    pub fn status(&self, kind: ItemKind, rows: &ProjectItems) -> String {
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
        match self.skill_status.as_ref() {
            Some(SkillStatus::EnabledInSync) => "Deployed",
            Some(SkillStatus::EnabledModified) => "Modified",
            Some(SkillStatus::EnabledOutdated) => "Outdated",
            Some(SkillStatus::ConflictUnmanaged) => "Conflict",
            _ if self.repair => "Needs repair",
            _ if self.selection.disabled => "Disabled override",
            _ if self.global => "Global",
            _ if kind == ItemKind::McpServer && self.selection.enabled => "No eligible target",
            _ => "Available",
        }
        .into()
    }

    pub fn matches(&self, filter: StatusFilter) -> bool {
        match filter {
            StatusFilter::All => true,
            StatusFilter::ProjectEnabled => self.selection.enabled,
            StatusFilter::DriftedOrNeedRepair => self.repair,
            StatusFilter::Global => self.global,
            StatusFilter::Available => {
                self.defined && self.editable && !self.selection.enabled && !self.selection.disabled
            }
        }
    }
}

pub type ProjectItems = BTreeMap<ItemKind, BTreeMap<String, ProjectItem>>;

#[derive(Clone, Copy)]
pub struct Snapshot<'a> {
    pub manifest: &'a Manifest,
    pub state: &'a ProjectState,
}

impl Snapshot<'_> {
    fn selection(
        &self,
        kind: ItemKind,
        id: &str,
        selection: &crate::project::McpSelection,
        registry: &Registry,
    ) -> ItemSelection {
        let m = self.manifest;
        let (direct, disabled, enabled) = match kind {
            ItemKind::Skill => (
                m.skills.is_enabled(id),
                m.skills.is_disabled(id),
                self.state.effective_enabled.contains(id),
            ),
            ItemKind::McpServer => {
                let key = registry.server_key(id);
                (
                    m.mcps.is_enabled(key) || m.mcps.is_enabled(id),
                    selection.disabled_servers.contains(id),
                    selection.enabled_servers.contains(id),
                )
            }
            ItemKind::Preset => {
                let enabled = if let Some((reg_id, preset)) = registry.find_preset(id) {
                    m.presets.is_enabled(preset.name.trim()) || m.presets.is_enabled(reg_id)
                } else {
                    m.presets.is_enabled(id)
                };
                (enabled, false, enabled)
            }
        };
        ItemSelection {
            enabled,
            direct,
            disabled,
        }
    }
}

struct ItemSpec<'a> {
    kind: ItemKind,
    id: &'a str,
    display: Option<&'a str>,
    description: Option<&'a str>,
    defined: bool,
    repair: bool,
    preset: Option<PresetData>,
}

struct ItemBuilder<'a> {
    registry: &'a Registry,
    registry_unavailable: bool,
    snapshot: Snapshot<'a>,
    mcp_plan: Option<&'a Plan>,
    mcp_selection: crate::project::McpSelection,
    rows: ProjectItems,
}

impl ItemBuilder<'_> {
    fn insert(&mut self, spec: ItemSpec<'_>) {
        let selection =
            self.snapshot
                .selection(spec.kind, spec.id, &self.mcp_selection, self.registry);
        let skill = self
            .snapshot
            .state
            .skills
            .get(spec.id)
            .filter(|_| spec.kind == ItemKind::Skill);
        let targets = if spec.kind == ItemKind::McpServer {
            target_statuses(
                self.mcp_plan,
                self.registry.server_key(spec.id),
                selection.enabled && spec.defined,
            )
        } else {
            BTreeMap::new()
        };
        let repair = spec.repair
            || targets
                .values()
                .any(|status| *status != TargetStatus::Deployed);
        self.rows.entry(spec.kind).or_default().insert(
            spec.id.to_owned(),
            ProjectItem {
                label: spec.display.unwrap_or(spec.id).to_owned(),
                description: spec
                    .description
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned),
                selection,
                defined: spec.defined,
                registry_unavailable: self.registry_unavailable
                    && matches!(spec.kind, ItemKind::Preset | ItemKind::McpServer),
                editable: skill.is_none_or(|s| s.status != SkillStatus::Unmanaged),
                global: skill.is_some_and(|s| s.is_global),
                repair,
                targets,
                skill_status: skill.map(|s| s.status.clone()),
                preset: spec.preset,
            },
        );
    }

    fn add_skills(&mut self) {
        for (id, skill) in &self.snapshot.state.skills {
            let repair = skill.status.is_drifted_or_repair()
                || (skill.catalog_entry.is_none() && self.snapshot.manifest.skills.is_disabled(id));
            self.insert(ItemSpec {
                kind: ItemKind::Skill,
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
            .mcp_servers
            .keys()
            .chain(&self.mcp_selection.missing_servers)
            .chain(self.registry.presets.values().flat_map(|p| &p.mcps))
            .cloned()
            .collect();
        for id in &ids {
            let server = self.registry.mcp_servers.get(id);
            self.insert(ItemSpec {
                kind: ItemKind::McpServer,
                id,
                display: server.map(|s| s.name.as_str()),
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
            self.insert(ItemSpec {
                kind: ItemKind::Preset,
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
            .snapshot
            .state
            .missing_presets
            .iter()
            .chain(&self.mcp_selection.missing_presets)
            .cloned()
            .collect();
        for key in &missing_keys {
            if self.registry.find_preset(key).is_some() {
                continue;
            }
            self.insert(ItemSpec {
                kind: ItemKind::Preset,
                id: key,
                display: None,
                description: None,
                defined: false,
                repair: !self.registry_unavailable,
                preset: Some(PresetData::default()),
            });
        }
    }
}

/// Build the Library from the current project snapshot and deployment plan.
pub fn items(
    registry: Option<&RegistryLoad>,
    snapshot: Snapshot<'_>,
    mcp_plan: Option<&Plan>,
) -> ProjectItems {
    let empty = Registry::default();
    let (registry, registry_unavailable) = match registry {
        Some(RegistryLoad::Loaded(registry)) => (registry.as_ref(), false),
        Some(RegistryLoad::Absent) => (&empty, false),
        Some(RegistryLoad::Failed(_)) | None => (&empty, true),
    };
    let mut builder = ItemBuilder {
        registry,
        registry_unavailable,
        snapshot,
        mcp_plan,
        mcp_selection: snapshot.manifest.mcp_selection(registry),
        rows: ProjectItems::new(),
    };
    builder.add_skills();
    builder.add_mcp_servers();
    builder.add_presets();
    builder.rows
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;

    use tempfile::TempDir;

    use crate::mcp::{Connection, McpServer};
    use crate::preset::Preset;
    use crate::project::evaluate_project;
    use crate::project::ledger::StateLedger;
    use crate::project::manifest::Manifest;
    use crate::registry::{Registry, RegistryLoad};
    use crate::skill::Skill;

    use super::{ItemKind, Snapshot, items};

    fn fixture_registry() -> Registry {
        let mut servers = BTreeMap::new();
        servers.insert(
            "docs".into(),
            McpServer {
                name: "Docs".into(),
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
        Registry {
            mcp_servers: servers,
            presets,
            ..Registry::default()
        }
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
        let catalog = Registry {
            installed_agents: BTreeSet::from(["codex".into()]),
            skills: Registry::index_skills(["rust-best", "rust-review"].into_iter().map(|name| {
                Skill {
                    name: name.into(),
                    description: None,
                    path: lib.join(name),
                    tags: vec![],
                    source_type: None,
                    source_ref: None,
                    deployed_to: vec![],
                }
            })),
            ..Registry::default()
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

        let load = RegistryLoad::Loaded(registry.into());
        let built = items(Some(&load), snap, None);
        let preset_row = &built[&ItemKind::Preset]["Rust"];
        assert!(preset_row.defined);
        assert!(preset_row.selection.enabled);
        let data = preset_row.preset.as_ref().unwrap();
        assert_eq!(data.registry_id.as_deref(), Some("rust_kit"));
        assert_eq!(data.member_counts(&built), (2, 3));
        // Member skill drift does not mark the preset itself as needing repair.
        assert!(!preset_row.repair);
        assert_eq!(preset_row.status(ItemKind::Preset, &built), "2/3");

        // Absent registry reports Missing, whereas Failed reports Registry unavailable.
        let state_no_reg = evaluate_project(&proj, &catalog, None, &manifest, &ledger).unwrap();
        let snap_no_reg = Snapshot {
            manifest: &manifest,
            state: &state_no_reg,
        };
        let absent_rows = items(Some(&RegistryLoad::Absent), snap_no_reg, None);
        assert_eq!(
            absent_rows[&ItemKind::Preset]["Rust"].status(ItemKind::Preset, &absent_rows),
            "Missing"
        );
        let failed = RegistryLoad::Failed("broken".into());
        let failed_rows = items(Some(&failed), snap_no_reg, None);
        assert_eq!(
            failed_rows[&ItemKind::Preset]["Rust"].status(ItemKind::Preset, &failed_rows),
            "Registry unavailable"
        );
    }
}
