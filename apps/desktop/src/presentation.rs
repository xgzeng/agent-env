//! Desktop-local presentation model for project resource issues and alerts.
//!
//! Derives one issue summary per `(ResourceKind, name)` from typed project facts
//! (`Project::items()`, `ProjectStatus`, `mcp_plan()`, `repair_detail`, and `HealthMonitor`)
//! without parsing display strings.

use std::collections::{BTreeMap, BTreeSet};

use agent_env::ResourceKind;
use agent_env::mcp::Connection;
use agent_env::mcp::health::{Availability, HealthEntry, HealthMonitor};
use agent_env::project::items::{ProjectItem, ProjectItems, TargetStatus};
use agent_env::project::mcp::plan::{ActionKind, DeploymentStatus, Plan};
use agent_env::project::{Project, ProjectStatus, RepairReason, Request, SkillStatus};
use agent_env::registry::RegistryLoad;
use nsh_core::prelude::*;

use crate::ui;

/// Unique key for a project resource row so identical names across kinds never collide.
pub(crate) type RowKey = (ResourceKind, String);

/// Visual severity tone for a desktop issue chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ChipTone {
    Warning,
    Danger,
}

/// Primary issue chip rendered for an affected project resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IssueChip {
    pub(crate) label: &'static str,
    pub(crate) tone: ChipTone,
}

/// Precedence-ordered finding category for a project resource.
///
/// Variant declaration order defines precedence from highest to lowest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum FindingKind {
    MissingDefinition,
    LocalModification,
    ForeignConflict,
    UnsupportedTarget,
    UnknownState,
    ProbeUnavailable,
    SafeDrift,
}

/// One typed, desktop-local reason explaining a finding on a project resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IssueReason {
    pub(crate) kind: FindingKind,
    pub(crate) target: Option<&'static str>,
    pub(crate) message: String,
}

/// Typed per-target state derived from `TargetStatus` and `FilePlan`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TargetState {
    Deployed,
    MissingDefinition,
    Conflict,
    Unsupported,
    Unknown,
    ConfirmationRequired,
    NeedsRepair,
}

/// Per-target deployment summary for a project resource (typically an MCP server).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TargetSummary {
    pub(crate) agent: &'static str,
    pub(crate) display_name: &'static str,
    pub(crate) state: TargetState,
    pub(crate) actions: Vec<ActionKind>,
    pub(crate) requires_confirmation: bool,
}

impl TargetSummary {
    /// Returns the native MCP config path for this target agent.
    pub(crate) fn config_path(&self) -> &'static str {
        match self.agent {
            "claude_code" => ".mcp.json",
            "codex" => ".codex/config.toml",
            "antigravity" => ".agents/mcp_config.json",
            _ => "native MCP config",
        }
    }

    /// Plain-language diagnosis and planned-change sentence for detail rows.
    pub(crate) fn diagnosis_and_plan(&self) -> String {
        let agent = self.display_name;
        let path = self.config_path();
        if let Some(first) = self.actions.first() {
            let suffix = if self.requires_confirmation {
                " Review before applying."
            } else {
                ""
            };
            return match first {
                ActionKind::Create => {
                    format!("{agent} is missing an entry in {path}. Repair will add it.{suffix}")
                }
                ActionKind::Adopt => format!(
                    "{agent} has a matching unmanaged entry in {path}. Repair will adopt it.{suffix}"
                ),
                ActionKind::Update => {
                    format!(
                        "{agent}'s entry in {path} is out of date. Repair will update it.{suffix}"
                    )
                }
                ActionKind::Remove => {
                    format!("{agent} has a stale entry in {path}. Repair will remove it.{suffix}")
                }
                ActionKind::Forget => format!(
                    "{agent}'s entry is already absent from {path}. Repair will clear ownership.{suffix}"
                ),
                ActionKind::Recover => format!(
                    "{agent} has an interrupted write in {path}. Repair will finish recording it.{suffix}"
                ),
            };
        }
        match self.state {
            TargetState::Deployed => format!("{agent} is in sync in {path}."),
            TargetState::MissingDefinition => {
                format!("{agent} references a server missing from the MCP Library.")
            }
            TargetState::Conflict => format!(
                "{agent} has an unmanaged conflicting entry in {path}. Review before overwriting."
            ),
            TargetState::Unsupported => format!(
                "{agent} cannot represent this server's transport or credential fields in {path}."
            ),
            TargetState::Unknown => {
                format!("{agent}'s configuration in {path} could not be inspected.")
            }
            TargetState::ConfirmationRequired => {
                format!("{agent} has manual edits in {path}. Review before overwriting.")
            }
            TargetState::NeedsRepair => {
                format!("{agent}'s entry in {path} needs repair.")
            }
        }
    }
}

/// Primary proposed action for an affected project resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProposedAction {
    Disable,
    Review,
    Recheck,
    Repair,
    UpdatePreset,
}

impl ProposedAction {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Disable => "Disable",
            Self::Review => "Review…",
            Self::Recheck => "Recheck",
            Self::Repair => "Repair",
            Self::UpdatePreset => "Update preset",
        }
    }
}

/// Controls allowed for a project resource row or detail page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AllowedControls {
    pub(crate) can_toggle: bool,
    pub(crate) can_disable: bool,
    pub(crate) can_review: bool,
    pub(crate) can_repair: bool,
    pub(crate) can_recheck: bool,
    pub(crate) can_edit: bool,
    pub(crate) can_inspect: bool,
    pub(crate) requires_confirmation: bool,
}

/// Non-drift state distinguishing intentional overrides and unmanaged files from drift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NonDriftState {
    IntentionalOverride,
    Unmanaged,
}

impl NonDriftState {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::IntentionalOverride => "Disabled override",
            Self::Unmanaged => "Unmanaged",
        }
    }
}

/// Unified desktop issue summary for one `(ResourceKind, name)` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowIssueSummary {
    pub(crate) key: RowKey,
    pub(crate) primary_chip: Option<IssueChip>,
    pub(crate) reasons: Vec<IssueReason>,
    pub(crate) targets: Vec<TargetSummary>,
    pub(crate) proposed_action: Option<ProposedAction>,
    pub(crate) controls: AllowedControls,
    pub(crate) non_drift: Option<NonDriftState>,
    pub(crate) repair_detail: Option<String>,
}

impl RowIssueSummary {
    /// Whether this resource currently has an active issue chip.
    pub(crate) fn is_affected(&self) -> bool {
        self.primary_chip.is_some()
    }

    /// All ordered reasons joined for accessible descriptions and tooltips.
    pub(crate) fn combined_reasons(&self) -> Option<String> {
        if self.reasons.is_empty() {
            return self.repair_detail.clone();
        }
        Some(
            self.reasons
                .iter()
                .map(|r| r.message.as_str())
                .collect::<Vec<_>>()
                .join("; "),
        )
    }

    /// Desktop-local status text for detail headers and key-value rows.
    pub(crate) fn status_label(&self, row: &ProjectItem, rows: &ProjectItems) -> String {
        if let Some(chip) = self.primary_chip {
            return chip.label.to_owned();
        }
        if let Some(non_drift) = self.non_drift {
            return non_drift.label().to_owned();
        }
        if self.key.0.is_preset() {
            let (selected, total) = row
                .preset
                .as_ref()
                .map_or((0, 0), |preset| preset.member_counts(rows));
            return format!("{selected}/{total}");
        }
        if row.selection.enabled {
            "Deployed".to_owned()
        } else {
            "Available".to_owned()
        }
    }
}

/// Action offered by a project-level alert banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectAlertAction {
    Reload,
}

/// Project-level alert shown above the resource list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectAlert {
    pub(crate) message: String,
    pub(crate) action: ProjectAlertAction,
}

/// Non-row project blocker kept separate from resource row counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NonRowBlocker {
    HardBlocker(String),
    McpPlanBlocker(String),
}

impl NonRowBlocker {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::HardBlocker(msg) | Self::McpPlanBlocker(msg) => msg.as_str(),
        }
    }
}

/// Full presentation model for a project's resource list and detail views.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectPresentation {
    pub(crate) project_alert: Option<ProjectAlert>,
    pub(crate) missing_servers: BTreeSet<String>,
    pub(crate) missing_presets: BTreeSet<String>,
    pub(crate) non_row_blockers: Vec<NonRowBlocker>,
    pub(crate) rows: BTreeMap<RowKey, RowIssueSummary>,
}

impl ProjectPresentation {
    /// Derives the complete desktop presentation model from a live [`Project`] and [`HealthMonitor`].
    pub(crate) fn from_project(
        project: &Project,
        rows: &ProjectItems,
        health: &HealthMonitor,
    ) -> Self {
        let mut server_connections = BTreeMap::new();
        let mut server_entry_keys = BTreeMap::new();
        let mut health_entries = BTreeMap::new();
        if let Some(reg) = project.definitions() {
            for (id, srv) in &reg.mcp_servers {
                server_connections.insert(id.clone(), srv.connection.clone());
                server_entry_keys.insert(id.clone(), reg.server_key(id).to_owned());
                if let Some(entry) = health.get(id, &srv.connection) {
                    health_entries.insert(id.clone(), entry.clone());
                }
            }
        }

        let mut repair_details = BTreeMap::new();
        for (&kind, map) in rows {
            for id in map.keys() {
                if let Some(detail) = project.repair_detail(kind, id, rows) {
                    repair_details.insert((kind, id.clone()), detail);
                }
            }
        }

        let registry_alert_message = match project.registry_load() {
            Some(RegistryLoad::Failed(err)) => Some(project.display_message(err)),
            _ => None,
        };

        Self::from_inputs(PresentationInput {
            rows,
            status: project.status(),
            registry_load: project.registry_load(),
            registry_alert_message,
            missing_servers: project.missing_enabled(ResourceKind::McpServer),
            missing_presets: project.missing_enabled(ResourceKind::Preset),
            server_connections: &server_connections,
            server_entry_keys: &server_entry_keys,
            repair_details: &repair_details,
            health_entries: &health_entries,
        })
    }

    /// Pure constructor from typed inputs, used by both production code and table tests.
    pub(crate) fn from_inputs(input: PresentationInput<'_>) -> Self {
        let registry_failed = matches!(input.registry_load, Some(RegistryLoad::Failed(_)));

        let project_alert = match input.registry_load {
            Some(RegistryLoad::Failed(err)) => Some(ProjectAlert {
                message: input
                    .registry_alert_message
                    .as_ref()
                    .cloned()
                    .unwrap_or_else(|| err.clone()),
                action: ProjectAlertAction::Reload,
            }),
            _ => None,
        };

        let mut non_row_blockers = Vec::new();
        for blocker in &input.status.hard_blockers {
            non_row_blockers.push(NonRowBlocker::HardBlocker(blocker.to_string()));
        }
        if let Some(plan) = input.status.mcp.as_ref() {
            let raw_registry_err = match input.registry_load {
                Some(RegistryLoad::Failed(err)) => Some(err.as_str()),
                _ => None,
            };
            for blocker in &plan.blockers {
                if raw_registry_err.is_some_and(|err| err == blocker) {
                    continue;
                }
                non_row_blockers.push(NonRowBlocker::McpPlanBlocker(blocker.clone()));
            }
        }

        let mut summaries = BTreeMap::new();
        for (&kind, map) in input.rows {
            for (id, row) in map {
                let key = (kind, id.clone());
                let summary = derive_row_summary(&input, registry_failed, kind, id, row);
                summaries.insert(key, summary);
            }
        }

        // A failed registry load suppresses missing-definition cleanup so transient parse/IO
        // failures never prompt users to delete valid project selections.
        let (missing_servers, missing_presets) = if registry_failed {
            (BTreeSet::new(), BTreeSet::new())
        } else {
            (input.missing_servers, input.missing_presets)
        };

        Self {
            project_alert,
            missing_servers,
            missing_presets,
            non_row_blockers,
            rows: summaries,
        }
    }

    /// Look up one row's summary by `(ResourceKind, name)`.
    pub(crate) fn row(&self, kind: ResourceKind, id: &str) -> Option<&RowIssueSummary> {
        self.rows.get(&(kind, id.to_owned()))
    }

    /// Count of distinct affected resource rows (each `(ResourceKind, name)` counted once).
    pub(crate) fn affected_count(&self) -> usize {
        self.rows.values().filter(|row| row.is_affected()).count()
    }

    /// Returns keys of rows eligible for batch `Repair all` (excludes missing, review-only, and probe-only).
    pub(crate) fn eligible_repair_keys(&self) -> Vec<RowKey> {
        self.rows
            .iter()
            .filter(|(_, summary)| {
                summary.controls.can_repair
                    && matches!(
                        summary.proposed_action,
                        Some(ProposedAction::Repair | ProposedAction::UpdatePreset)
                    )
            })
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Builds a single batched [`Request`] for all eligible repairable resources.
    pub(crate) fn repair_all_request(&self, project: &Project) -> Option<Request> {
        let keys = self.eligible_repair_keys();
        if keys.is_empty() {
            return None;
        }
        Some(Request::batch(
            keys.into_iter()
                .map(|(kind, id)| project.repair_item_request(kind, id)),
        ))
    }

    /// Whether the unified project issues banner has anything to display.
    pub(crate) fn has_banner(&self) -> bool {
        self.project_alert.is_some()
            || self.affected_count() > 0
            || !self.missing_servers.is_empty()
            || !self.missing_presets.is_empty()
            || !self.non_row_blockers.is_empty()
    }

    /// Returns whether a project header warning is already represented by the unified banner.
    pub(crate) fn represents_header_warning(&self, warning: &str) -> bool {
        self.project_alert
            .as_ref()
            .is_some_and(|alert| alert.message == warning)
            || self
                .non_row_blockers
                .iter()
                .any(|blocker| blocker.message() == warning)
    }
}

/// Structured explanation of how a resource is selected in the current project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SelectionSource {
    pub(crate) summary: String,
    pub(crate) deployed_presets: Vec<(Option<String>, String)>,
    pub(crate) pending_presets: Vec<String>,
}

/// Derives selection source copy (direct, via named presets, both, or explicit exclusion),
/// distinguishing deployed preset membership from pending catalog membership changes.
pub(crate) fn describe_selection_source(
    kind: ResourceKind,
    id: &str,
    row: &ProjectItem,
    rows: &ProjectItems,
) -> SelectionSource {
    let mut deployed_presets = Vec::new();
    let mut pending_presets = Vec::new();

    if !kind.is_preset() {
        for (_, preset_row) in rows.get(&ResourceKind::Preset).into_iter().flatten() {
            let Some(preset) = preset_row.preset.as_ref() else {
                continue;
            };
            if !preset_row.selection.enabled {
                continue;
            }
            if preset.saved_member(kind, id) {
                deployed_presets.push((preset.registry_id.clone(), preset_row.label.clone()));
            } else {
                let in_catalog = match kind {
                    ResourceKind::Skill => preset.skills.contains(id),
                    ResourceKind::McpServer => preset.mcps.contains(id),
                    ResourceKind::Preset => false,
                };
                if in_catalog {
                    pending_presets.push(preset_row.label.clone());
                }
            }
        }
    }

    let names = |list: &[(Option<String>, String)]| -> String {
        list.iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut summary = if row.selection.disabled {
        if deployed_presets.is_empty() {
            "Excluded by project override".to_owned()
        } else {
            format!(
                "Excluded by project override (overrides {})",
                names(&deployed_presets)
            )
        }
    } else if row.selection.direct && !deployed_presets.is_empty() {
        format!("Selected directly and via {}", names(&deployed_presets))
    } else if row.selection.direct {
        "Selected directly".to_owned()
    } else if !deployed_presets.is_empty() {
        format!("Enabled via {}", names(&deployed_presets))
    } else if row.selection.enabled {
        "Enabled".to_owned()
    } else {
        "Not enabled in this project".to_owned()
    };

    if !pending_presets.is_empty() {
        summary.push_str(&format!(
            " · pending in catalog preset: {}",
            pending_presets.join(", ")
        ));
    }

    SelectionSource {
        summary,
        deployed_presets,
        pending_presets,
    }
}

/// Renders a semantic issue chip paired with a distinct shape/icon and label so meaning survives grayscale.
pub(crate) fn issue_chip(test_id: Option<&str>, chip: IssueChip, tooltip: String) -> AnyElement {
    let (bg, fg, border_col): (ui::ThemeColor, ui::ThemeColor, ui::ThemeColor) = match chip.tone {
        ChipTone::Danger => (ui::error_surface, ui::danger_foreground, ui::danger_border),
        ChipTone::Warning => (
            ui::warning_badge_surface,
            ui::warning_foreground,
            ui::warning_border,
        ),
    };
    let shape = match chip.tone {
        ChipTone::Danger => view()
            .w(px(6.0))
            .h(px(6.0))
            .rounded_full()
            .bg(fg)
            .into_element(),
        ChipTone::Warning => ui::warning_icon().into_element(),
    };
    let mut el = view()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(2.0))
        .rounded_full()
        .border_1()
        .border_color(border_col)
        .bg(bg)
        .text_color(fg)
        .role(AccessibilityRole::Image)
        .label(chip.label)
        .tooltip(ui::styled_tooltip(tooltip))
        .child(shape)
        .child(
            text(chip.label)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD),
        );
    if let Some(id) = test_id {
        el = el.test_id(id);
    }
    el.into_element()
}

/// Typed inputs to [`ProjectPresentation::from_inputs`].
pub(crate) struct PresentationInput<'a> {
    pub(crate) rows: &'a ProjectItems,
    pub(crate) status: &'a ProjectStatus,
    pub(crate) registry_load: Option<&'a RegistryLoad>,
    pub(crate) registry_alert_message: Option<String>,
    pub(crate) missing_servers: BTreeSet<String>,
    pub(crate) missing_presets: BTreeSet<String>,
    pub(crate) server_connections: &'a BTreeMap<String, Connection>,
    pub(crate) server_entry_keys: &'a BTreeMap<String, String>,
    pub(crate) repair_details: &'a BTreeMap<RowKey, String>,
    pub(crate) health_entries: &'a BTreeMap<String, HealthEntry>,
}

fn derive_row_summary(
    input: &PresentationInput<'_>,
    registry_failed: bool,
    kind: ResourceKind,
    id: &str,
    row: &ProjectItem,
) -> RowIssueSummary {
    let key = (kind, id.to_owned());
    let repair_detail = input.repair_details.get(&key).cloned();
    let mcp_plan = input.status.mcp.as_ref();
    let entry_key = input
        .server_entry_keys
        .get(id)
        .map(String::as_str)
        .unwrap_or(id);

    let non_drift = if !row.editable || matches!(row.skill_status, Some(SkillStatus::Unmanaged)) {
        Some(NonDriftState::Unmanaged)
    } else if row.selection.disabled
        || matches!(row.skill_status, Some(SkillStatus::DisabledOverride))
    {
        Some(NonDriftState::IntentionalOverride)
    } else {
        None
    };

    let targets = derive_targets(kind, entry_key, row, mcp_plan);
    let mut reasons = Vec::new();
    let mut has_no_eligible_target = false;
    let mut has_unknown_target = false;
    let mut has_confirmation_required = false;
    let mut preset_membership_changed = false;

    let registry_unavailable =
        row.registry_unavailable || (registry_failed && kind != ResourceKind::Skill);

    // 1. Confirmed missing definitions (suppressed when registry load failed).
    if !registry_unavailable {
        let missing_def = !row.defined
            || matches!(row.skill_status, Some(SkillStatus::MissingFromLibrary))
            || targets
                .iter()
                .any(|t| t.state == TargetState::MissingDefinition);
        if missing_def {
            let msg = match kind {
                ResourceKind::Skill => "Skill definition is missing from the library.".to_owned(),
                ResourceKind::McpServer => "Not found in MCP Library.".to_owned(),
                ResourceKind::Preset => {
                    "Preset definition is missing from the registry.".to_owned()
                }
            };
            push_reason(&mut reasons, FindingKind::MissingDefinition, None, msg);
        } else if kind == ResourceKind::Preset
            && row.selection.enabled
            && let Some(preset) = row.preset.as_ref()
        {
            let mut missing_members = Vec::new();
            for skill_id in &preset.skills {
                if let Some(member) = input
                    .rows
                    .get(&ResourceKind::Skill)
                    .and_then(|m| m.get(skill_id))
                    && !member.defined
                    && !member.registry_unavailable
                {
                    missing_members.push(member.label.clone());
                }
            }
            for mcp_id in &preset.mcps {
                if let Some(member) = input
                    .rows
                    .get(&ResourceKind::McpServer)
                    .and_then(|m| m.get(mcp_id))
                    && !member.defined
                    && !member.registry_unavailable
                {
                    missing_members.push(member.label.clone());
                }
            }
            if !missing_members.is_empty() {
                push_reason(
                    &mut reasons,
                    FindingKind::MissingDefinition,
                    None,
                    format!("Includes missing members: {}", missing_members.join(", ")),
                );
            }
        }
    }

    // 2. Skill-specific typed findings.
    if let Some(skill_status) = row.skill_status.as_ref() {
        match skill_status {
            SkillStatus::EnabledModified => {
                push_reason(
                    &mut reasons,
                    FindingKind::LocalModification,
                    None,
                    format!("Local edits in .agents/skills/{id}."),
                );
            }
            SkillStatus::ConflictUnmanaged => {
                push_reason(
                    &mut reasons,
                    FindingKind::ForeignConflict,
                    None,
                    format!("Unmanaged copy conflicts with .agents/skills/{id}."),
                );
            }
            SkillStatus::EnabledNeedRepair(repair_reasons) => {
                let mut has_safe = false;
                for reason in repair_reasons {
                    match reason {
                        RepairReason::LinksOutOfSync {
                            missing_links,
                            foreign_links,
                            obsolete_links,
                        } => {
                            if !foreign_links.is_empty() {
                                push_reason(
                                    &mut reasons,
                                    FindingKind::ForeignConflict,
                                    None,
                                    format!("Foreign link conflict: {}", foreign_links.join(", ")),
                                );
                            }
                            if !missing_links.is_empty() {
                                has_safe = true;
                                push_reason(
                                    &mut reasons,
                                    FindingKind::SafeDrift,
                                    None,
                                    format!("Missing link: {}", missing_links.join(", ")),
                                );
                            }
                            if !obsolete_links.is_empty() {
                                has_safe = true;
                                push_reason(
                                    &mut reasons,
                                    FindingKind::SafeDrift,
                                    None,
                                    format!("Obsolete link: {}", obsolete_links.join(", ")),
                                );
                            }
                        }
                        RepairReason::MissingCanonicalDir => {
                            has_safe = true;
                            push_reason(
                                &mut reasons,
                                FindingKind::SafeDrift,
                                None,
                                format!("Missing .agents/skills/{id}."),
                            );
                        }
                        RepairReason::AdoptFreshClone => {
                            has_safe = true;
                            push_reason(
                                &mut reasons,
                                FindingKind::SafeDrift,
                                None,
                                "Local copy matches library and can be adopted.".to_owned(),
                            );
                        }
                        RepairReason::LedgerHashRepair => {
                            has_safe = true;
                            push_reason(
                                &mut reasons,
                                FindingKind::SafeDrift,
                                None,
                                "State ledger hash is out of date.".to_owned(),
                            );
                        }
                    }
                }
                if !has_safe
                    && reasons
                        .iter()
                        .all(|r| r.kind != FindingKind::ForeignConflict)
                {
                    push_reason(
                        &mut reasons,
                        FindingKind::SafeDrift,
                        None,
                        "Skill deployment needs repair.".to_owned(),
                    );
                }
            }
            SkillStatus::EnabledOutdated => {
                push_reason(
                    &mut reasons,
                    FindingKind::SafeDrift,
                    None,
                    "Central library has a newer version.".to_owned(),
                );
            }
            SkillStatus::Stale { on_disk: true } => {
                push_reason(
                    &mut reasons,
                    FindingKind::SafeDrift,
                    None,
                    "No longer enabled; deployed copy remains on disk.".to_owned(),
                );
            }
            SkillStatus::Stale { on_disk: false } => {
                push_reason(
                    &mut reasons,
                    FindingKind::SafeDrift,
                    None,
                    "No longer enabled; orphaned ledger or links remain.".to_owned(),
                );
            }
            SkillStatus::MissingFromLibrary
            | SkillStatus::EnabledInSync
            | SkillStatus::DisabledOverride
            | SkillStatus::Unmanaged
            | SkillStatus::LibraryOnly => {}
        }
    }

    // 3. Per-target MCP deployment findings (preserving all targets on multi-target rows).
    if !registry_unavailable {
        if kind == ResourceKind::McpServer
            && row.selection.enabled
            && row.defined
            && targets.is_empty()
        {
            has_no_eligible_target = true;
            push_reason(
                &mut reasons,
                FindingKind::UnsupportedTarget,
                None,
                "No eligible active target agent in this project.".to_owned(),
            );
        }

        for target in &targets {
            match target.state {
                TargetState::Conflict => {
                    push_reason(
                        &mut reasons,
                        FindingKind::ForeignConflict,
                        Some(target.agent),
                        format!(
                            "{}: foreign or unmanaged MCP entry conflict.",
                            target.display_name
                        ),
                    );
                }
                TargetState::Unsupported => {
                    push_reason(
                        &mut reasons,
                        FindingKind::UnsupportedTarget,
                        Some(target.agent),
                        format!(
                            "{}: server transport or fields are unsupported.",
                            target.display_name
                        ),
                    );
                }
                TargetState::Unknown => {
                    has_unknown_target = true;
                    push_reason(
                        &mut reasons,
                        FindingKind::UnknownState,
                        Some(target.agent),
                        format!(
                            "{}: target configuration state is unknown.",
                            target.display_name
                        ),
                    );
                }
                TargetState::ConfirmationRequired => {
                    has_confirmation_required = true;
                    push_reason(
                        &mut reasons,
                        FindingKind::UnknownState,
                        Some(target.agent),
                        format!(
                            "{}: native change requires confirmation.",
                            target.display_name
                        ),
                    );
                }
                TargetState::NeedsRepair => {
                    if target.requires_confirmation {
                        has_confirmation_required = true;
                        push_reason(
                            &mut reasons,
                            FindingKind::UnknownState,
                            Some(target.agent),
                            format!(
                                "{}: {} (confirmation required).",
                                target.display_name,
                                format_actions(&target.actions)
                            ),
                        );
                    } else {
                        push_reason(
                            &mut reasons,
                            FindingKind::SafeDrift,
                            Some(target.agent),
                            format!(
                                "{}: {}.",
                                target.display_name,
                                format_actions(&target.actions)
                            ),
                        );
                    }
                }
                TargetState::Deployed | TargetState::MissingDefinition => {}
            }
        }
    }

    // 4. Failed MCP health probe (only for enabled, defined servers with matching connection).
    if kind == ResourceKind::McpServer
        && row.selection.enabled
        && row.defined
        && !registry_unavailable
        && let (Some(current_conn), Some(entry)) = (
            input.server_connections.get(id),
            input.health_entries.get(id),
        )
        && entry.connection == *current_conn
        && entry.availability() == Availability::Unavailable
    {
        push_reason(
            &mut reasons,
            FindingKind::ProbeUnavailable,
            None,
            format!("Server probe failed: {}", entry.summary_line()),
        );
    }

    // 5. Preset drift (membership changes or defined members needing repair).
    if kind == ResourceKind::Preset
        && row.defined
        && !registry_unavailable
        && let Some(preset) = row.preset.as_ref()
    {
        if preset.changed() {
            preset_membership_changed = true;
            push_reason(
                &mut reasons,
                FindingKind::SafeDrift,
                None,
                "Update saved membership to match preset changes.".to_owned(),
            );
        } else if row.repair {
            push_reason(
                &mut reasons,
                FindingKind::SafeDrift,
                None,
                repair_detail
                    .clone()
                    .unwrap_or_else(|| "Preset members need repair.".to_owned()),
            );
        }
    }

    // 6. Fallback safe drift when `row.repair` is set without a more specific typed source.
    if row.repair
        && !registry_unavailable
        && row.defined
        && reasons.is_empty()
        && non_drift.is_none()
    {
        push_reason(
            &mut reasons,
            FindingKind::SafeDrift,
            None,
            repair_detail
                .clone()
                .unwrap_or_else(|| "Resource deployment needs repair.".to_owned()),
        );
    }

    // Sort all reasons by precedence while preserving relative discovery order within each tier.
    reasons.sort_by_key(|r| r.kind);

    let primary_kind = reasons.first().map(|r| r.kind);
    let primary_chip = primary_kind.map(|finding| match finding {
        FindingKind::MissingDefinition => IssueChip {
            label: "Missing",
            tone: ChipTone::Danger,
        },
        FindingKind::LocalModification => IssueChip {
            label: "Modified",
            tone: ChipTone::Warning,
        },
        FindingKind::ForeignConflict => IssueChip {
            label: "Conflict",
            tone: ChipTone::Warning,
        },
        FindingKind::UnsupportedTarget => IssueChip {
            label: if has_no_eligible_target {
                "No eligible target"
            } else {
                "Unsupported"
            },
            tone: ChipTone::Warning,
        },
        FindingKind::UnknownState => IssueChip {
            label: if has_unknown_target {
                "Unknown"
            } else {
                "Needs review"
            },
            tone: ChipTone::Warning,
        },
        FindingKind::ProbeUnavailable => IssueChip {
            label: "Unavailable",
            tone: ChipTone::Danger,
        },
        FindingKind::SafeDrift => IssueChip {
            label: "Needs repair",
            tone: ChipTone::Warning,
        },
    });

    let server_defined = kind == ResourceKind::McpServer
        && row.defined
        && !registry_unavailable
        && input.server_connections.contains_key(id);
    let preset_defined = kind == ResourceKind::Preset
        && row.defined
        && !registry_unavailable
        && row
            .preset
            .as_ref()
            .and_then(|p| p.registry_id.as_ref())
            .is_some();

    let can_disable =
        !registry_unavailable && !row.defined && row.editable && row.selection.enabled;

    let requires_confirmation = matches!(
        primary_kind,
        Some(
            FindingKind::LocalModification
                | FindingKind::ForeignConflict
                | FindingKind::UnknownState
        )
    ) || has_confirmation_required;

    let can_review = row.can_sync()
        && (matches!(
            primary_kind,
            Some(FindingKind::LocalModification | FindingKind::ForeignConflict)
        ) || (primary_kind == Some(FindingKind::UnknownState)
            && has_confirmation_required
            && !has_unknown_target));

    let can_repair = row.can_sync() && primary_kind == Some(FindingKind::SafeDrift);

    let proposed_action = match primary_kind {
        Some(FindingKind::MissingDefinition) if can_disable => Some(ProposedAction::Disable),
        Some(FindingKind::LocalModification) if can_review => Some(ProposedAction::Review),
        Some(FindingKind::ForeignConflict) if can_review => Some(ProposedAction::Review),
        Some(FindingKind::UnknownState) if can_review => Some(ProposedAction::Review),
        Some(FindingKind::ProbeUnavailable) if server_defined => Some(ProposedAction::Recheck),
        Some(FindingKind::SafeDrift) if can_repair => {
            if preset_membership_changed {
                Some(ProposedAction::UpdatePreset)
            } else {
                Some(ProposedAction::Repair)
            }
        }
        _ => None,
    };

    let controls = AllowedControls {
        can_toggle: row.editable,
        can_disable,
        can_review,
        can_repair,
        can_recheck: server_defined,
        can_edit: server_defined || preset_defined,
        can_inspect: server_defined,
        requires_confirmation,
    };

    RowIssueSummary {
        key,
        primary_chip,
        reasons,
        targets,
        proposed_action,
        controls,
        non_drift,
        repair_detail,
    }
}

fn derive_targets(
    kind: ResourceKind,
    entry_key: &str,
    row: &ProjectItem,
    mcp_plan: Option<&Plan>,
) -> Vec<TargetSummary> {
    if kind != ResourceKind::McpServer {
        return Vec::new();
    }
    let mut targets = Vec::with_capacity(row.targets.len());
    for (&agent_key, &target_status) in &row.targets {
        let file = mcp_plan.and_then(|plan| plan.files.iter().find(|f| f.agent == agent_key));
        let actions: Vec<ActionKind> = file
            .map(|f| {
                f.actions
                    .iter()
                    .filter(|a| a.server == entry_key)
                    .map(|a| a.kind)
                    .collect()
            })
            .unwrap_or_default();
        let requires_confirmation = file.is_some_and(|f| {
            f.actions.iter().any(|a| a.server == entry_key && a.confirm)
                || matches!(
                    f.statuses.get(entry_key),
                    Some(DeploymentStatus::ConfirmationRequired)
                )
        });
        let state = match file.and_then(|f| f.statuses.get(entry_key)) {
            Some(DeploymentStatus::MissingDefinition) => TargetState::MissingDefinition,
            Some(DeploymentStatus::UnmanagedConflict | DeploymentStatus::RecoveryConflict) => {
                TargetState::Conflict
            }
            Some(DeploymentStatus::UnsupportedMapping) => TargetState::Unsupported,
            Some(DeploymentStatus::ConfirmationRequired) => TargetState::ConfirmationRequired,
            Some(DeploymentStatus::InSync) if actions.is_empty() => TargetState::Deployed,
            _ if !actions.is_empty() => TargetState::NeedsRepair,
            _ => match target_status {
                TargetStatus::Deployed => TargetState::Deployed,
                TargetStatus::NeedsRepair => TargetState::NeedsRepair,
                TargetStatus::Unsupported => TargetState::Unsupported,
                TargetStatus::Conflict => TargetState::Conflict,
                TargetStatus::Unknown => TargetState::Unknown,
            },
        };
        targets.push(TargetSummary {
            agent: agent_key,
            display_name: agent_env::agent::display_name(agent_key),
            state,
            actions,
            requires_confirmation,
        });
    }
    targets
}

fn push_reason(
    reasons: &mut Vec<IssueReason>,
    kind: FindingKind,
    target: Option<&'static str>,
    message: String,
) {
    if !reasons.iter().any(|existing| {
        existing.kind == kind && existing.target == target && existing.message == message
    }) {
        reasons.push(IssueReason {
            kind,
            target,
            message,
        });
    }
}

fn format_actions(actions: &[ActionKind]) -> String {
    if actions.is_empty() {
        return "deployment needs repair".to_owned();
    }
    actions
        .iter()
        .map(|kind| match kind {
            ActionKind::Create => "create native entry",
            ActionKind::Adopt => "adopt matching native entry",
            ActionKind::Update => "update native entry",
            ActionKind::Remove => "remove stale native entry",
            ActionKind::Forget => "clear missing ownership",
            ActionKind::Recover => "recover interrupted write",
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use agent_env::blocker::HardBlocker;
    use agent_env::mcp::probe::ProbeOutcome;
    use agent_env::project::items::{ItemSelection, PresetData};
    use agent_env::project::mcp::journal::{EntryState, PendingWrite};
    use agent_env::project::mcp::plan::{Action, FilePlan};

    fn test_action(server: &str, kind: ActionKind, confirm: bool) -> Action {
        Action {
            server: server.to_owned(),
            kind,
            write: PendingWrite {
                before: EntryState::Absent,
                after: EntryState::Absent,
            },
            confirm,
            discarded_fields: Vec::new(),
        }
    }

    fn plan_with(files: Vec<FilePlan>, blockers: Vec<String>) -> Plan {
        let mut plan = Plan::default();
        plan.files = files;
        plan.blockers = blockers;
        plan
    }

    fn stdio_conn(cmd: &str) -> Connection {
        Connection::Stdio {
            command: cmd.to_owned(),
            args: Vec::new(),
            env: BTreeMap::new(),
        }
    }

    fn base_item(label: &str) -> ProjectItem {
        ProjectItem {
            label: label.to_owned(),
            description: None,
            selection: ItemSelection {
                enabled: true,
                direct: true,
                disabled: false,
            },
            defined: true,
            registry_unavailable: false,
            editable: true,
            repair: false,
            targets: BTreeMap::new(),
            skill_status: None,
            preset: None,
        }
    }

    fn health_entry(id: &str, conn: Connection, outcome: ProbeOutcome) -> HealthEntry {
        let mut monitor = HealthMonitor::default();
        monitor.record_outcome(id, conn.clone(), outcome);
        monitor
            .get(id, &conn)
            .expect("recorded entry should be present")
            .clone()
    }

    fn empty_status(mcp: Option<Plan>) -> ProjectStatus {
        ProjectStatus {
            warnings: Vec::new(),
            hard_blockers: Vec::new(),
            mcp,
        }
    }

    #[test]
    fn precedence_table_for_mixed_simultaneous_findings() {
        struct Case {
            name: &'static str,
            kind: ResourceKind,
            row: ProjectItem,
            plan: Option<Plan>,
            health: Option<HealthEntry>,
            expected_chip: Option<IssueChip>,
            expected_action: Option<ProposedAction>,
            expected_findings: &'static [FindingKind],
        }

        let conn = stdio_conn("srv");
        let failed_probe = health_entry(
            "srv",
            conn.clone(),
            ProbeOutcome::failed("timed out", Duration::from_millis(50)),
        );
        let ok_probe = health_entry(
            "srv",
            conn.clone(),
            ProbeOutcome::connected(Some("srv".into()), None, Some(2), Duration::from_millis(12)),
        );

        let cases = [
            Case {
                name: "missing definition outranks conflict and drift",
                kind: ResourceKind::McpServer,
                row: ProjectItem {
                    defined: false,
                    repair: true,
                    targets: [("codex", TargetStatus::Conflict)].into(),
                    ..base_item("srv")
                },
                plan: Some(plan_with(
                    vec![FilePlan {
                        agent: "codex",
                        actions: vec![test_action("srv", ActionKind::Remove, false)],
                        statuses: [("srv".into(), DeploymentStatus::UnmanagedConflict)].into(),
                        changes: BTreeMap::new(),
                    }],
                    Vec::new(),
                )),
                health: None,
                expected_chip: Some(IssueChip {
                    label: "Missing",
                    tone: ChipTone::Danger,
                }),
                expected_action: Some(ProposedAction::Disable),
                expected_findings: &[FindingKind::MissingDefinition, FindingKind::ForeignConflict],
            },
            Case {
                name: "local edits get amber Modified and guarded Review",
                kind: ResourceKind::Skill,
                row: ProjectItem {
                    repair: true,
                    skill_status: Some(SkillStatus::EnabledModified),
                    ..base_item("my-skill")
                },
                plan: None,
                health: None,
                expected_chip: Some(IssueChip {
                    label: "Modified",
                    tone: ChipTone::Warning,
                }),
                expected_action: Some(ProposedAction::Review),
                expected_findings: &[FindingKind::LocalModification],
            },
            Case {
                name: "foreign conflict outranks failed probe and safe drift while preserving secondary reasons",
                kind: ResourceKind::McpServer,
                row: ProjectItem {
                    repair: true,
                    targets: [
                        ("codex", TargetStatus::Conflict),
                        ("claude_code", TargetStatus::NeedsRepair),
                    ]
                    .into(),
                    ..base_item("srv")
                },
                plan: Some(plan_with(
                    vec![
                        FilePlan {
                            agent: "codex",
                            actions: Vec::new(),
                            statuses: [("srv".into(), DeploymentStatus::UnmanagedConflict)].into(),
                            changes: BTreeMap::new(),
                        },
                        FilePlan {
                            agent: "claude_code",
                            actions: vec![test_action("srv", ActionKind::Create, false)],
                            statuses: BTreeMap::new(),
                            changes: BTreeMap::new(),
                        },
                    ],
                    Vec::new(),
                )),
                health: Some(failed_probe.clone()),
                expected_chip: Some(IssueChip {
                    label: "Conflict",
                    tone: ChipTone::Warning,
                }),
                expected_action: Some(ProposedAction::Review),
                expected_findings: &[
                    FindingKind::ForeignConflict,
                    FindingKind::ProbeUnavailable,
                    FindingKind::SafeDrift,
                ],
            },
            Case {
                name: "unsupported target outranks failed probe and safe drift",
                kind: ResourceKind::McpServer,
                row: ProjectItem {
                    repair: true,
                    targets: [
                        ("codex", TargetStatus::Unsupported),
                        ("claude_code", TargetStatus::NeedsRepair),
                    ]
                    .into(),
                    ..base_item("srv")
                },
                plan: Some(plan_with(
                    vec![
                        FilePlan {
                            agent: "codex",
                            actions: Vec::new(),
                            statuses: [("srv".into(), DeploymentStatus::UnsupportedMapping)].into(),
                            changes: BTreeMap::new(),
                        },
                        FilePlan {
                            agent: "claude_code",
                            actions: vec![test_action("srv", ActionKind::Update, false)],
                            statuses: BTreeMap::new(),
                            changes: BTreeMap::new(),
                        },
                    ],
                    Vec::new(),
                )),
                health: Some(failed_probe.clone()),
                expected_chip: Some(IssueChip {
                    label: "Unsupported",
                    tone: ChipTone::Warning,
                }),
                expected_action: None,
                expected_findings: &[
                    FindingKind::UnsupportedTarget,
                    FindingKind::ProbeUnavailable,
                    FindingKind::SafeDrift,
                ],
            },
            Case {
                name: "unknown state outranks failed probe and retains guarded state",
                kind: ResourceKind::McpServer,
                row: ProjectItem {
                    targets: [("codex", TargetStatus::Unknown)].into(),
                    ..base_item("srv")
                },
                plan: Some(Plan::default()),
                health: Some(failed_probe.clone()),
                expected_chip: Some(IssueChip {
                    label: "Unknown",
                    tone: ChipTone::Warning,
                }),
                expected_action: None,
                expected_findings: &[FindingKind::UnknownState, FindingKind::ProbeUnavailable],
            },
            Case {
                name: "failed probe outranks safe drift and offers Recheck",
                kind: ResourceKind::McpServer,
                row: ProjectItem {
                    repair: true,
                    targets: [("codex", TargetStatus::NeedsRepair)].into(),
                    ..base_item("srv")
                },
                plan: Some(plan_with(
                    vec![FilePlan {
                        agent: "codex",
                        actions: vec![test_action("srv", ActionKind::Create, false)],
                        statuses: BTreeMap::new(),
                        changes: BTreeMap::new(),
                    }],
                    Vec::new(),
                )),
                health: Some(failed_probe),
                expected_chip: Some(IssueChip {
                    label: "Unavailable",
                    tone: ChipTone::Danger,
                }),
                expected_action: Some(ProposedAction::Recheck),
                expected_findings: &[FindingKind::ProbeUnavailable, FindingKind::SafeDrift],
            },
            Case {
                name: "safe drift gets amber Needs repair with Repair",
                kind: ResourceKind::Skill,
                row: ProjectItem {
                    repair: true,
                    skill_status: Some(SkillStatus::EnabledNeedRepair(vec![
                        RepairReason::MissingCanonicalDir,
                    ])),
                    ..base_item("my-skill")
                },
                plan: None,
                health: None,
                expected_chip: Some(IssueChip {
                    label: "Needs repair",
                    tone: ChipTone::Warning,
                }),
                expected_action: Some(ProposedAction::Repair),
                expected_findings: &[FindingKind::SafeDrift],
            },
            Case {
                name: "healthy enabled MCP with ready probe has no chip",
                kind: ResourceKind::McpServer,
                row: ProjectItem {
                    targets: [("codex", TargetStatus::Deployed)].into(),
                    ..base_item("srv")
                },
                plan: Some(plan_with(
                    vec![FilePlan {
                        agent: "codex",
                        actions: Vec::new(),
                        statuses: [("srv".into(), DeploymentStatus::InSync)].into(),
                        changes: BTreeMap::new(),
                    }],
                    Vec::new(),
                )),
                health: Some(ok_probe),
                expected_chip: None,
                expected_action: None,
                expected_findings: &[],
            },
        ];

        for case in cases {
            let id = case.row.label.clone();
            let mut rows = ProjectItems::new();
            rows.entry(case.kind)
                .or_default()
                .insert(id.clone(), case.row);
            let status = empty_status(case.plan);
            let server_connections = [(id.clone(), conn.clone())].into();
            let server_entry_keys = [(id.clone(), id.clone())].into();
            let health_entries = case
                .health
                .map(|entry| [(id.clone(), entry)].into())
                .unwrap_or_default();

            let pres = ProjectPresentation::from_inputs(PresentationInput {
                rows: &rows,
                status: &status,
                registry_load: Some(&RegistryLoad::Loaded(std::sync::Arc::default())),
                registry_alert_message: None,
                missing_servers: BTreeSet::new(),
                missing_presets: BTreeSet::new(),
                server_connections: &server_connections,
                server_entry_keys: &server_entry_keys,
                repair_details: &BTreeMap::new(),
                health_entries: &health_entries,
            });

            let summary = pres.row(case.kind, &id).expect("row summary should exist");
            assert_eq!(
                summary.primary_chip, case.expected_chip,
                "case: {}",
                case.name
            );
            assert_eq!(
                summary.proposed_action, case.expected_action,
                "case: {}",
                case.name
            );
            let actual_kinds: Vec<FindingKind> = summary.reasons.iter().map(|r| r.kind).collect();
            assert_eq!(actual_kinds, case.expected_findings, "case: {}", case.name);
        }
    }

    #[test]
    fn failed_registry_load_emits_reload_alert_and_suppresses_missing_cleanup() {
        let mut rows = ProjectItems::new();
        rows.entry(ResourceKind::McpServer).or_default().insert(
            "ghost".into(),
            ProjectItem {
                defined: false,
                registry_unavailable: true,
                repair: false,
                ..base_item("ghost")
            },
        );
        let reg_err = "Failed to parse presets.toml".to_owned();
        let status = ProjectStatus {
            warnings: Vec::new(),
            hard_blockers: vec![HardBlocker::new("Project is locked")],
            mcp: Some(plan_with(
                Vec::new(),
                vec![reg_err.clone(), "Malformed .codex/config.toml".into()],
            )),
        };
        let load = RegistryLoad::Failed(reg_err.clone());

        let pres = ProjectPresentation::from_inputs(PresentationInput {
            rows: &rows,
            status: &status,
            registry_load: Some(&load),
            registry_alert_message: Some(reg_err.clone()),
            missing_servers: ["ghost".into()].into(),
            missing_presets: ["broken".into()].into(),
            server_connections: &BTreeMap::new(),
            server_entry_keys: &BTreeMap::new(),
            repair_details: &BTreeMap::new(),
            health_entries: &BTreeMap::new(),
        });

        assert_eq!(
            pres.project_alert,
            Some(ProjectAlert {
                message: reg_err,
                action: ProjectAlertAction::Reload,
            })
        );
        assert!(pres.missing_servers.is_empty());
        assert!(pres.missing_presets.is_empty());
        assert_eq!(pres.affected_count(), 0);
        // Hard blocker + non-duplicate MCP plan blocker kept separate from row counts.
        assert_eq!(pres.non_row_blockers.len(), 2);
        assert_eq!(pres.non_row_blockers[0].message(), "Project is locked");
        assert_eq!(
            pres.non_row_blockers[1].message(),
            "Malformed .codex/config.toml"
        );
        assert!(pres.represents_header_warning("Failed to parse presets.toml"));
        assert!(pres.represents_header_warning("Project is locked"));
        assert!(!pres.represents_header_warning("Unrelated project warning"));
        let ghost = pres.row(ResourceKind::McpServer, "ghost").unwrap();
        assert_eq!(ghost.primary_chip, None);
        assert!(!ghost.controls.can_disable);
    }

    #[test]
    fn absent_registry_with_no_selections_is_clean() {
        let mut rows = ProjectItems::new();
        rows.entry(ResourceKind::Skill).or_default().insert(
            "notes".into(),
            ProjectItem {
                skill_status: Some(SkillStatus::EnabledInSync),
                ..base_item("notes")
            },
        );
        let status = empty_status(Some(Plan::default()));

        let pres = ProjectPresentation::from_inputs(PresentationInput {
            rows: &rows,
            status: &status,
            registry_load: Some(&RegistryLoad::Absent),
            registry_alert_message: None,
            missing_servers: BTreeSet::new(),
            missing_presets: BTreeSet::new(),
            server_connections: &BTreeMap::new(),
            server_entry_keys: &BTreeMap::new(),
            repair_details: &BTreeMap::new(),
            health_entries: &BTreeMap::new(),
        });

        assert!(pres.project_alert.is_none());
        assert!(pres.non_row_blockers.is_empty());
        assert_eq!(pres.affected_count(), 0);
        assert_eq!(
            pres.row(ResourceKind::Skill, "notes").unwrap().primary_chip,
            None
        );
    }

    #[test]
    fn missing_preset_members_mark_member_and_enabled_preset_with_correct_disable_eligibility() {
        let mut rows = ProjectItems::new();
        rows.entry(ResourceKind::Preset).or_default().insert(
            "Research".into(),
            ProjectItem {
                preset: Some(PresetData {
                    registry_id: Some("research".into()),
                    skills: ["gone-skill".into()].into(),
                    mcps: ["gone-mcp".into()].into(),
                    ..PresetData::default()
                }),
                ..base_item("Research")
            },
        );
        rows.entry(ResourceKind::Skill).or_default().insert(
            "gone-skill".into(),
            ProjectItem {
                defined: false,
                skill_status: Some(SkillStatus::MissingFromLibrary),
                selection: ItemSelection {
                    enabled: true,
                    direct: false,
                    disabled: false,
                },
                ..base_item("gone-skill")
            },
        );
        rows.entry(ResourceKind::McpServer).or_default().insert(
            "gone-mcp".into(),
            ProjectItem {
                defined: false,
                selection: ItemSelection {
                    enabled: false,
                    direct: false,
                    disabled: false,
                },
                ..base_item("gone-mcp")
            },
        );
        let status = empty_status(Some(Plan::default()));

        let pres = ProjectPresentation::from_inputs(PresentationInput {
            rows: &rows,
            status: &status,
            registry_load: Some(&RegistryLoad::Loaded(std::sync::Arc::default())),
            registry_alert_message: None,
            missing_servers: BTreeSet::new(),
            missing_presets: BTreeSet::new(),
            server_connections: &BTreeMap::new(),
            server_entry_keys: &BTreeMap::new(),
            repair_details: &BTreeMap::new(),
            health_entries: &BTreeMap::new(),
        });

        let skill = pres.row(ResourceKind::Skill, "gone-skill").unwrap();
        assert_eq!(
            skill.primary_chip,
            Some(IssueChip {
                label: "Missing",
                tone: ChipTone::Danger,
            })
        );
        assert_eq!(skill.proposed_action, Some(ProposedAction::Disable));
        assert!(skill.controls.can_disable);

        // Disabled missing member is confirmed missing, but Disable is not eligible.
        let mcp = pres.row(ResourceKind::McpServer, "gone-mcp").unwrap();
        assert_eq!(
            mcp.primary_chip,
            Some(IssueChip {
                label: "Missing",
                tone: ChipTone::Danger,
            })
        );
        assert_eq!(mcp.proposed_action, None);
        assert!(!mcp.controls.can_disable);

        // Enabled preset itself is defined, so it shows Missing for its missing members without Disable.
        let preset = pres.row(ResourceKind::Preset, "Research").unwrap();
        assert_eq!(
            preset.primary_chip,
            Some(IssueChip {
                label: "Missing",
                tone: ChipTone::Danger,
            })
        );
        assert!(!preset.controls.can_disable);
        assert_eq!(pres.affected_count(), 3);
    }

    #[test]
    fn stale_health_and_pending_probes_do_not_report_failure() {
        let old_conn = stdio_conn("old-cmd");
        let new_conn = stdio_conn("new-cmd");
        let stale_failed = health_entry(
            "srv",
            old_conn,
            ProbeOutcome::failed("timed out", Duration::from_millis(50)),
        );

        let mut rows = ProjectItems::new();
        rows.entry(ResourceKind::McpServer).or_default().insert(
            "srv".into(),
            ProjectItem {
                targets: [("codex", TargetStatus::Deployed)].into(),
                ..base_item("srv")
            },
        );
        let status = empty_status(Some(Plan::default()));
        let server_connections = [("srv".into(), new_conn)].into();
        let health_entries = [("srv".into(), stale_failed)].into();

        let pres = ProjectPresentation::from_inputs(PresentationInput {
            rows: &rows,
            status: &status,
            registry_load: Some(&RegistryLoad::Loaded(std::sync::Arc::default())),
            registry_alert_message: None,
            missing_servers: BTreeSet::new(),
            missing_presets: BTreeSet::new(),
            server_connections: &server_connections,
            server_entry_keys: &BTreeMap::new(),
            repair_details: &BTreeMap::new(),
            health_entries: &health_entries,
        });

        let srv = pres.row(ResourceKind::McpServer, "srv").unwrap();
        assert_eq!(srv.primary_chip, None);
        assert_eq!(pres.affected_count(), 0);
    }

    #[test]
    fn name_collisions_across_kinds_are_keyed_independently() {
        let conn = stdio_conn("shared");
        let failed = health_entry(
            "shared",
            conn.clone(),
            ProbeOutcome::failed("timed out", Duration::from_millis(50)),
        );
        let mut rows = ProjectItems::new();
        rows.entry(ResourceKind::Skill).or_default().insert(
            "shared".into(),
            ProjectItem {
                repair: true,
                skill_status: Some(SkillStatus::EnabledModified),
                ..base_item("shared")
            },
        );
        rows.entry(ResourceKind::McpServer).or_default().insert(
            "shared".into(),
            ProjectItem {
                targets: [("codex", TargetStatus::Deployed)].into(),
                ..base_item("shared")
            },
        );
        rows.entry(ResourceKind::Preset).or_default().insert(
            "shared".into(),
            ProjectItem {
                preset: Some(PresetData::default()),
                ..base_item("shared")
            },
        );
        let status = empty_status(Some(Plan::default()));
        let server_connections = [("shared".into(), conn)].into();
        let health_entries = [("shared".into(), failed)].into();

        let pres = ProjectPresentation::from_inputs(PresentationInput {
            rows: &rows,
            status: &status,
            registry_load: Some(&RegistryLoad::Loaded(std::sync::Arc::default())),
            registry_alert_message: None,
            missing_servers: BTreeSet::new(),
            missing_presets: BTreeSet::new(),
            server_connections: &server_connections,
            server_entry_keys: &BTreeMap::new(),
            repair_details: &BTreeMap::new(),
            health_entries: &health_entries,
        });

        assert_eq!(
            pres.row(ResourceKind::Skill, "shared")
                .unwrap()
                .primary_chip,
            Some(IssueChip {
                label: "Modified",
                tone: ChipTone::Warning,
            })
        );
        assert_eq!(
            pres.row(ResourceKind::McpServer, "shared")
                .unwrap()
                .primary_chip,
            Some(IssueChip {
                label: "Unavailable",
                tone: ChipTone::Danger,
            })
        );
        assert_eq!(
            pres.row(ResourceKind::Preset, "shared")
                .unwrap()
                .primary_chip,
            None
        );
        assert_eq!(pres.affected_count(), 2);
    }

    #[test]
    fn disabled_resources_overrides_and_unmanaged_files_are_not_drift() {
        let conn = stdio_conn("disabled-srv");
        let failed = health_entry(
            "disabled-srv",
            conn.clone(),
            ProbeOutcome::failed("timed out", Duration::from_millis(50)),
        );
        let mut rows = ProjectItems::new();
        rows.entry(ResourceKind::Skill).or_default().insert(
            "overridden".into(),
            ProjectItem {
                selection: ItemSelection {
                    enabled: false,
                    direct: false,
                    disabled: true,
                },
                skill_status: Some(SkillStatus::DisabledOverride),
                ..base_item("overridden")
            },
        );
        rows.entry(ResourceKind::Skill).or_default().insert(
            "local-only".into(),
            ProjectItem {
                editable: false,
                selection: ItemSelection::default(),
                skill_status: Some(SkillStatus::Unmanaged),
                ..base_item("local-only")
            },
        );
        rows.entry(ResourceKind::McpServer).or_default().insert(
            "disabled-srv".into(),
            ProjectItem {
                selection: ItemSelection::default(),
                ..base_item("disabled-srv")
            },
        );
        let status = empty_status(Some(Plan::default()));
        let server_connections = [("disabled-srv".into(), conn)].into();
        let health_entries = [("disabled-srv".into(), failed)].into();

        let pres = ProjectPresentation::from_inputs(PresentationInput {
            rows: &rows,
            status: &status,
            registry_load: Some(&RegistryLoad::Loaded(std::sync::Arc::default())),
            registry_alert_message: None,
            missing_servers: BTreeSet::new(),
            missing_presets: BTreeSet::new(),
            server_connections: &server_connections,
            server_entry_keys: &BTreeMap::new(),
            repair_details: &BTreeMap::new(),
            health_entries: &health_entries,
        });

        let overridden = pres.row(ResourceKind::Skill, "overridden").unwrap();
        assert_eq!(overridden.primary_chip, None);
        assert_eq!(
            overridden.non_drift,
            Some(NonDriftState::IntentionalOverride)
        );

        let unmanaged = pres.row(ResourceKind::Skill, "local-only").unwrap();
        assert_eq!(unmanaged.primary_chip, None);
        assert_eq!(unmanaged.non_drift, Some(NonDriftState::Unmanaged));
        assert!(!unmanaged.controls.can_toggle);

        let disabled_srv = pres.row(ResourceKind::McpServer, "disabled-srv").unwrap();
        assert_eq!(disabled_srv.primary_chip, None);
        assert_eq!(pres.affected_count(), 0);
    }

    #[test]
    fn two_targets_on_one_row_preserve_both_targets_and_count_row_once() {
        let mut rows = ProjectItems::new();
        rows.entry(ResourceKind::McpServer).or_default().insert(
            "dual".into(),
            ProjectItem {
                repair: true,
                targets: [
                    ("codex", TargetStatus::Conflict),
                    ("claude_code", TargetStatus::Unsupported),
                ]
                .into(),
                ..base_item("dual")
            },
        );
        let plan = plan_with(
            vec![
                FilePlan {
                    agent: "codex",
                    actions: Vec::new(),
                    statuses: [("dual".into(), DeploymentStatus::UnmanagedConflict)].into(),
                    changes: BTreeMap::new(),
                },
                FilePlan {
                    agent: "claude_code",
                    actions: Vec::new(),
                    statuses: [("dual".into(), DeploymentStatus::UnsupportedMapping)].into(),
                    changes: BTreeMap::new(),
                },
            ],
            Vec::new(),
        );
        let status = empty_status(Some(plan));

        let pres = ProjectPresentation::from_inputs(PresentationInput {
            rows: &rows,
            status: &status,
            registry_load: Some(&RegistryLoad::Loaded(std::sync::Arc::default())),
            registry_alert_message: None,
            missing_servers: BTreeSet::new(),
            missing_presets: BTreeSet::new(),
            server_connections: &BTreeMap::new(),
            server_entry_keys: &BTreeMap::new(),
            repair_details: &BTreeMap::new(),
            health_entries: &BTreeMap::new(),
        });

        let dual = pres.row(ResourceKind::McpServer, "dual").unwrap();
        assert_eq!(dual.targets.len(), 2);
        assert_eq!(
            dual.primary_chip,
            Some(IssueChip {
                label: "Conflict",
                tone: ChipTone::Warning,
            })
        );
        let kinds: Vec<FindingKind> = dual.reasons.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            vec![FindingKind::ForeignConflict, FindingKind::UnsupportedTarget]
        );
        assert_eq!(pres.affected_count(), 1);
    }

    #[test]
    fn repair_all_batches_only_eligible_drift_and_per_agent_copy_explains_diagnosis_and_plan() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("proj");
        let drift_src = temp.path().join("drift-skill");
        let mod_src = temp.path().join("mod-skill");
        let reg_dir = temp.path().join("reg");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&drift_src).unwrap();
        std::fs::create_dir_all(&mod_src).unwrap();
        std::fs::write(drift_src.join("SKILL.md"), "v1").unwrap();
        std::fs::write(mod_src.join("SKILL.md"), "original").unwrap();

        let catalog = agent_env::registry::Registry {
            skills: agent_env::registry::Registry::index_skills([
                agent_env::skill::Skill {
                    name: "drift".into(),
                    path: drift_src.clone(),
                    description: None,
                    tags: vec![],
                    source_type: None,
                    source_ref: None,
                },
                agent_env::skill::Skill {
                    name: "modified".into(),
                    path: mod_src,
                    description: None,
                    tags: vec![],
                    source_type: None,
                    source_ref: None,
                },
            ]),
            ..agent_env::registry::Registry::default()
        };
        let mut project = Project::with_registry(&root, catalog, reg_dir).unwrap();
        let init_req = Request::batch([
            Request::disable_agents(["codex", "claude_code", "antigravity"]),
            project.item_request(ResourceKind::Skill, "drift".into(), true),
            project.item_request(ResourceKind::Skill, "modified".into(), true),
        ]);
        let agent_env::project::ApplyOutcome::Confirm(confirm) = project.apply(init_req).unwrap()
        else {
            panic!("expected init confirmation");
        };
        assert!(matches!(
            project.confirm(confirm).unwrap(),
            agent_env::project::ApplyOutcome::Applied
        ));

        // Zero eligible when healthy.
        let health = HealthMonitor::default();
        let healthy_pres = ProjectPresentation::from_project(&project, &project.items(), &health);
        assert!(healthy_pres.eligible_repair_keys().is_empty());
        assert!(healthy_pres.repair_all_request(&project).is_none());

        // Introduce safe drift (library update for `drift`) + local edit (review-only for `modified`).
        std::fs::write(drift_src.join("SKILL.md"), "v2").unwrap();
        std::fs::write(root.join(".agents/skills/modified/SKILL.md"), "local-edit").unwrap();
        project.refresh().unwrap();

        let rows = project.items();
        let pres = ProjectPresentation::from_project(&project, &rows, &health);
        assert_eq!(pres.affected_count(), 2);
        // Only `drift` is eligible for Repair all; `modified` is excluded (Review…).
        assert_eq!(
            pres.eligible_repair_keys(),
            vec![(ResourceKind::Skill, "drift".into())]
        );

        let batch = pres
            .repair_all_request(&project)
            .expect("should build repair-all batch");
        // Preflight via Project::plan succeeds without touching `modified`.
        let planned = project.plan(&batch).unwrap();
        assert!(planned.hard_blockers.is_empty());
        assert!(planned.confirmable_blockers.is_empty());

        // Apply batch: `drift` is updated to v2, `modified` local edit is preserved!
        assert!(matches!(
            project.apply(batch).unwrap(),
            agent_env::project::ApplyOutcome::Applied
        ));
        assert_eq!(
            std::fs::read_to_string(root.join(".agents/skills/drift/SKILL.md")).unwrap(),
            "v2"
        );
        assert_eq!(
            std::fs::read_to_string(root.join(".agents/skills/modified/SKILL.md")).unwrap(),
            "local-edit"
        );

        // Repeated repair check: no remaining eligible items.
        let after = ProjectPresentation::from_project(&project, &project.items(), &health);
        assert!(after.eligible_repair_keys().is_empty());
        assert!(after.repair_all_request(&project).is_none());

        // Per-agent diagnosis and planned-change copy replaces opaque action chips.
        let target = TargetSummary {
            agent: "claude_code",
            display_name: "Claude Code",
            state: TargetState::NeedsRepair,
            actions: vec![ActionKind::Create],
            requires_confirmation: false,
        };
        assert_eq!(
            target.diagnosis_and_plan(),
            "Claude Code is missing an entry in .mcp.json. Repair will add it."
        );
    }

    #[test]
    fn selection_source_distinguishes_direct_overlapping_presets_pending_and_explicit_off() {
        let mut rows = ProjectItems::new();
        rows.entry(ResourceKind::Preset).or_default().insert(
            "Core".into(),
            ProjectItem {
                preset: Some(PresetData {
                    registry_id: Some("core".into()),
                    skills: ["shared".into()].into(),
                    ..PresetData::default()
                }),
                ..base_item("Core")
            },
        );
        rows.entry(ResourceKind::Preset).or_default().insert(
            "Extra".into(),
            ProjectItem {
                preset: Some(PresetData {
                    registry_id: Some("extra".into()),
                    skills: ["shared".into(), "pending-only".into()].into(),
                    added: agent_env::project::PresetMembership {
                        skills: ["pending-only".into()].into(),
                        mcps: BTreeSet::new(),
                    },
                    ..PresetData::default()
                }),
                ..base_item("Extra")
            },
        );

        let direct_and_presets = ProjectItem {
            selection: ItemSelection {
                enabled: true,
                direct: true,
                disabled: false,
            },
            ..base_item("shared")
        };
        let src =
            describe_selection_source(ResourceKind::Skill, "shared", &direct_and_presets, &rows);
        assert_eq!(src.summary, "Selected directly and via Core, Extra");
        assert_eq!(src.deployed_presets.len(), 2);

        let excluded = ProjectItem {
            selection: ItemSelection {
                enabled: false,
                direct: false,
                disabled: true,
            },
            ..base_item("shared")
        };
        let ex_src = describe_selection_source(ResourceKind::Skill, "shared", &excluded, &rows);
        assert!(ex_src.summary.contains("Excluded by project override"));
        assert!(ex_src.summary.contains("Core, Extra"));

        let pending = ProjectItem {
            selection: ItemSelection::default(),
            ..base_item("pending-only")
        };
        let p_src = describe_selection_source(ResourceKind::Skill, "pending-only", &pending, &rows);
        assert!(p_src.deployed_presets.is_empty());
        assert_eq!(p_src.pending_presets, vec!["Extra"]);
        assert!(p_src.summary.contains("pending in catalog preset: Extra"));
    }
}
