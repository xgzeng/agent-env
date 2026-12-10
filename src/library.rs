//! Library row facts shared by the interactive project views.
use std::collections::{BTreeMap, BTreeSet};

use crate::config::Manifest;
use crate::engine::{MutationIntent, ProjectState, SkillStatus};
use crate::mcp::{
    paths::Target,
    plan::{DeploymentStatus, Plan},
    registry::Registry,
};
use crate::skills_manager::Catalog;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    SkillPreset,
    Skill,
    McpPreset,
    McpServer,
}

impl Kind {
    pub fn member_kind(self) -> Option<Self> {
        match self {
            Self::SkillPreset => Some(Self::Skill),
            Self::McpPreset => Some(Self::McpServer),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::SkillPreset => "Skill preset",
            Self::Skill => "Skill",
            Self::McpPreset => "MCP preset",
            Self::McpServer => "MCP server",
        }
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

fn target_statuses(
    plan: Option<&Plan>,
    id: &str,
    selected: bool,
) -> BTreeMap<Target, TargetStatus> {
    let mut results = BTreeMap::new();
    let Some(plan) = plan else { return results };
    if selected {
        results.extend(
            plan.eligible_targets
                .iter()
                .map(|target| (*target, TargetStatus::Unknown)),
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
        results.insert(file.target, status);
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
    pub targets: BTreeMap<Target, TargetStatus>,
    pub saved_skill_status: Option<SkillStatus>,
    pub members: BTreeSet<String>,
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
        if let Some(child) = kind.member_kind() {
            if self.repair {
                return "Needs repair".into();
            }
            let selected = self
                .members
                .iter()
                .filter(|id| {
                    rows.get(&child)
                        .and_then(|items| items.get(*id))
                        .is_some_and(|item| item.draft.enabled)
                })
                .count();
            return format!("{selected}/{}", self.members.len());
        }
        if let Some(first) = self.targets.values().next() {
            if self.targets.values().any(|value| value != first) {
                return "Mixed".into();
            }
            return match first {
                TargetStatus::Deployed => "Deployed",
                TargetStatus::Unknown => "Status unknown",
                TargetStatus::Unsupported => "Unsupported",
                TargetStatus::Conflict => "Conflict",
                TargetStatus::NeedsRepair => "Needs repair",
            }
            .into();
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
            Kind::SkillPreset => {
                let enabled = m.presets.is_enabled(id);
                (enabled, false, enabled)
            }
            Kind::McpPreset => {
                let key = registry.preset_key(id);
                let enabled = m.presets.is_enabled(key) || m.presets.is_enabled(id);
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

/// Build from existing snapshots. Only the saved MCP plan contributes deployment drift.
pub fn rows(
    catalog: &Catalog,
    registry: Option<&Registry>,
    saved: Snapshot<'_>,
    draft: Snapshot<'_>,
    saved_mcp: Option<&Plan>,
    edits: &[MutationIntent],
) -> Rows {
    let empty = Registry::default();
    let readable = registry.is_some();
    let registry = registry.unwrap_or(&empty);
    let before = registry.selection(saved.manifest, catalog);
    let after = registry.selection(draft.manifest, catalog);
    let mut updates = BTreeSet::new();
    collect_updates(edits, &mut updates);
    let empty_links = BTreeSet::new();
    let mut rows = Rows::new();
    let mut make = |kind,
                    id: &String,
                    display: Option<&str>,
                    description: Option<&str>,
                    defined,
                    repair,
                    members| {
        let old = saved.selection(kind, id, &before, registry);
        let new = draft.selection(kind, id, &after, registry);
        let skill = draft.state.skills.get(id).filter(|_| kind == Kind::Skill);
        let old_skill = saved.state.skills.get(id).filter(|_| kind == Kind::Skill);
        let links_changed = old_skill.map_or(&empty_links, |s| &s.desired_links)
            != skill.map_or(&empty_links, |s| &s.desired_links);
        let targets = if kind == Kind::McpServer {
            target_statuses(saved_mcp, id, old.enabled && defined)
        } else {
            BTreeMap::new()
        };
        let repair = repair
            || targets
                .values()
                .any(|status| *status != TargetStatus::Deployed);
        rows.entry(kind).or_default().insert(
            id.clone(),
            Row {
                label: display.map_or_else(|| id.clone(), str::to_owned),
                description: description
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned),
                saved: old,
                draft: new,
                defined,
                registry_unavailable: !readable
                    && matches!(kind, Kind::McpPreset | Kind::McpServer),
                editable: skill.is_none_or(|s| s.status != SkillStatus::Unmanaged),
                global: skill.is_some_and(|s| s.is_global),
                repair,
                targets,
                saved_skill_status: old_skill.map(|s| s.status.clone()),
                links_changed,
                pending: old != new
                    || links_changed
                    || (kind == Kind::Skill && updates.contains(id.as_str())),
                members,
            },
        );
    };
    let saved_only = saved
        .state
        .skills
        .iter()
        .filter(|(id, _)| !draft.state.skills.contains_key(*id));
    for (id, skill) in draft.state.skills.iter().chain(saved_only) {
        let repair = saved.state.skills.get(id).is_some_and(|s| {
            s.status.is_drifted_or_repair()
                || (s.catalog_entry.is_none() && saved.manifest.skills.is_disabled(id))
        });
        make(
            Kind::Skill,
            id,
            None,
            skill
                .catalog_entry
                .as_ref()
                .and_then(|entry| entry.description.as_deref()),
            skill.catalog_entry.is_some(),
            repair,
            BTreeSet::new(),
        );
    }
    for id in catalog
        .presets
        .iter()
        .map(|p| &p.name)
        .chain(&draft.state.missing_presets)
        .chain(&saved.state.missing_presets)
    {
        let preset = catalog.find_preset(id);
        make(
            Kind::SkillPreset,
            id,
            None,
            preset.and_then(|p| p.description.as_deref()),
            preset.is_some(),
            saved.state.missing_presets.contains(id),
            draft
                .state
                .preset_members
                .get(id)
                .cloned()
                .unwrap_or_default(),
        );
    }
    for id in registry
        .servers
        .keys()
        .chain(&after.missing_servers)
        .chain(&before.missing_servers)
        .chain(registry.presets.values().flat_map(|p| &p.members))
        .collect::<BTreeSet<_>>()
    {
        let server = registry.servers.get(id);
        make(
            Kind::McpServer,
            id,
            server.and_then(|s| s.name.as_deref()),
            server.and_then(|s| s.description.as_deref()),
            server.is_some(),
            readable && server.is_none(),
            BTreeSet::new(),
        );
    }
    for id in registry
        .presets
        .keys()
        .chain(&after.missing_presets)
        .chain(&before.missing_presets)
    {
        let preset = registry.presets.get(id);
        if preset.is_none()
            && (draft.state.missing_presets.contains(id)
                || saved.state.missing_presets.contains(id))
        {
            continue;
        }
        make(
            Kind::McpPreset,
            id,
            preset.and_then(|p| p.name.as_deref()),
            preset.and_then(|p| p.description.as_deref()),
            preset.is_some(),
            readable && before.missing_presets.contains(id),
            preset.map(|p| p.members.clone()).unwrap_or_default(),
        );
    }
    for (parent, child) in [
        (Kind::SkillPreset, Kind::Skill),
        (Kind::McpPreset, Kind::McpServer),
    ] {
        let drifted: BTreeSet<_> = rows
            .get(&child)
            .into_iter()
            .flatten()
            .filter(|(_, row)| row.repair)
            .map(|(id, _)| id.clone())
            .collect();
        for row in rows
            .get_mut(&parent)
            .into_iter()
            .flat_map(|r| r.values_mut())
        {
            row.repair |= !row.members.is_disjoint(&drifted);
        }
    }
    rows
}
