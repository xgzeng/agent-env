//! TUI application state, filtering, nucleo-matcher search, and confirmation workflow.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config as MatcherConfig, Matcher, Utf32Str};

use crate::config::Manifest;
use crate::engine::exec::{CommitOutcome, FaultHook, commit_mutation_with_hook};
use crate::engine::plan::{MutationIntent, PlannedMutation, plan_mutation_with_protected};
use crate::engine::{AgentState, ProjectState, SkillStatus, evaluate_project};
use crate::error::{AppError, ConfirmableBlocker, HardBlocker};
use crate::hash::{SkillDoc, parse_skill_md};
use crate::ledger::StateLedger;
use crate::skills_manager::{Catalog, load_catalog};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainTab {
    Catalog,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    List,
    Preview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PendingSkillChange {
    Enable,
    Disable,
    Links,
}

impl PendingSkillChange {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Enable => "Pending enable",
            Self::Disable => "Pending disable",
            Self::Links => "Pending link changes",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusFilter {
    All,
    ProjectEnabled,
    DriftedOrNeedRepair,
    Global,
    Available,
}

impl StatusFilter {
    pub(super) const OPTIONS: [Self; 5] = [
        Self::All,
        Self::ProjectEnabled,
        Self::DriftedOrNeedRepair,
        Self::Global,
        Self::Available,
    ];

    pub(super) fn index(self) -> usize {
        self as usize
    }

    pub(super) fn move_highlight(self, delta: isize) -> Self {
        Self::OPTIONS[self
            .index()
            .saturating_add_signed(delta)
            .min(Self::OPTIONS.len() - 1)]
    }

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListItem {
    Preset {
        name: String,
        missing: bool,
    },
    VirtualGroup {
        name: String,
    },
    Skill {
        name: String,
        preset: Option<String>,
    },
    McpPreset {
        id: String,
    },
    McpServer {
        id: String,
        preset: Option<String>,
    },
}

impl ListItem {
    /// Returns whether this row can be selected by the list cursor.
    pub fn is_selectable(&self) -> bool {
        !matches!(self, Self::VirtualGroup { .. })
    }
}

pub(super) enum PresetFold {
    Collapse,
    Expand,
    Toggle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModalState {
    None,
    StatusFilter {
        highlighted: StatusFilter,
    },
    Confirm {
        plan: Box<PlannedMutation>,
        blockers: Vec<ConfirmableBlocker>,
        revised: bool,
        after_save: AfterSave,
    },
    HardError {
        title: String,
        blockers: Vec<HardBlocker>,
    },
    Partial {
        summary: Box<crate::engine::ExecutionSummary>,
        pending: Vec<String>,
        error: String,
    },
    Help,
    QuitUnsaved {
        selected: QuitChoice,
    },
}

/// The action highlighted in the unsaved-changes dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitChoice {
    Save,
    Discard,
}

impl QuitChoice {
    pub(super) fn other(self) -> Self {
        match self {
            Self::Save => Self::Discard,
            Self::Discard => Self::Save,
        }
    }
}

/// What to do after the draft has been saved successfully.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterSave {
    KeepEditing,
    Quit,
}

pub struct AppState {
    pub project_root: PathBuf,
    pub cli_override: Option<PathBuf>,
    pub protected_paths: Vec<PathBuf>,
    pub catalog: Catalog,
    pub manifest: Manifest,
    pub state: ProjectState,
    pub tab: MainTab,
    pub view_mode: ViewMode,
    pub settings_cursor: usize,
    pub(super) search_cursor: Option<usize>,
    pub search_query: String,
    pub status_filter: StatusFilter,
    pub filtered_items: Vec<ListItem>,
    pub selected_idx: usize,
    folded_skill_presets: HashSet<String>,
    folded_mcp_presets: HashSet<String>,
    pub preview_scroll: u16,
    pub cached_skill_doc: Option<(String, SkillDoc)>,
    pub modal: ModalState,
    pub toast: Option<String>,
    pub should_quit: bool,
    pending: Vec<MutationIntent>,
    saved_state: Option<ProjectState>,
    pub(super) registry_path: Option<PathBuf>,
    pub(super) mcp_registry: crate::mcp::registry::Registry,
    pub(super) mcp_plan: Option<crate::mcp::plan::Plan>,
    matcher: Matcher,
}

impl AppState {
    /// Initializes TUI state from `project_root` and `catalog`.
    pub fn new(
        project_root: &Path,
        catalog: Catalog,
        cli_override: Option<PathBuf>,
    ) -> Result<Self, AppError> {
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let protected = catalog.protected_paths(home.as_deref());
        let mut app = Self::new_with_protected(project_root, catalog, cli_override, protected)?;
        app.set_mcp_registry_path(crate::mcp::commands::registry_path()?);
        Ok(app)
    }

    /// Initializes TUI state with explicit `protected_paths` (for deterministic tests).
    pub fn new_with_protected(
        project_root: &Path,
        catalog: Catalog,
        cli_override: Option<PathBuf>,
        protected_paths: Vec<PathBuf>,
    ) -> Result<Self, AppError> {
        let manifest = Manifest::load(project_root)?;
        let ledger = StateLedger::load(project_root)?;
        let state = evaluate_project(project_root, &catalog, &manifest, &ledger)?;

        let mut app = Self {
            project_root: project_root.to_path_buf(),
            cli_override,
            protected_paths,
            catalog,
            manifest,
            state,
            tab: MainTab::Catalog,
            view_mode: ViewMode::List,
            settings_cursor: 0,
            search_cursor: None,
            search_query: String::new(),
            status_filter: StatusFilter::All,
            filtered_items: Vec::new(),
            selected_idx: 0,
            folded_skill_presets: HashSet::new(),
            folded_mcp_presets: HashSet::new(),
            preview_scroll: 0,
            cached_skill_doc: None,
            modal: ModalState::None,
            toast: None,
            should_quit: false,
            pending: Vec::new(),
            saved_state: None,
            registry_path: None,
            mcp_registry: Default::default(),
            mcp_plan: None,
            matcher: Matcher::new(MatcherConfig::DEFAULT),
        };
        app.rebuild_filtered_items();
        Ok(app)
    }

    /// Re-evaluates manifest, ledger, and filesystem state without spawning Skills Manager CLI.
    pub fn refresh_local(&mut self) -> Result<(), AppError> {
        self.refresh_mcp_catalog();
        if self.has_pending_changes() {
            let plan = self.plan_draft(MutationIntent::Batch(self.pending.clone()))?;
            self.saved_state = Some(plan.initial_state);
            self.update_view(plan.target_manifest, plan.target_state);
            return Ok(());
        }
        self.load_saved_view()
    }

    fn load_saved_view(&mut self) -> Result<(), AppError> {
        let manifest = Manifest::load(&self.project_root)?;
        let ledger = StateLedger::load(&self.project_root)?;
        let state = evaluate_project(&self.project_root, &self.catalog, &manifest, &ledger)?;
        self.saved_state = None;
        self.update_view(manifest, state);
        Ok(())
    }

    fn update_view(&mut self, manifest: Manifest, state: ProjectState) {
        self.manifest = manifest;
        self.state = state;
        self.settings_cursor = self.settings_cursor.min(self.state.agents.len());
        self.cached_skill_doc = None;
        self.refresh_mcp_plan();
        self.rebuild_filtered_items();
    }

    pub(super) fn set_mcp_registry_path(&mut self, path: PathBuf) {
        self.registry_path = Some(path);
        self.refresh_mcp_catalog();
        self.refresh_mcp_plan();
        self.rebuild_filtered_items();
    }

    fn refresh_mcp_catalog(&mut self) {
        if let Some(path) = &self.registry_path {
            match crate::mcp::registry::load(path) {
                Ok(registry) => self.mcp_registry = registry.unwrap_or_default(),
                Err(error) => {
                    self.mcp_registry = Default::default();
                    self.toast = Some(error.to_string());
                }
            }
        }
    }

    fn refresh_mcp_plan(&mut self) {
        self.mcp_plan = self.registry_path.as_deref().map(|path| {
            crate::mcp::plan::plan(
                &self.project_root,
                path,
                &self.manifest,
                &self.catalog,
                &self.protected_paths,
            )
        });
    }

    pub(super) fn mcp_selection(&self) -> crate::mcp::McpSelection {
        let presets = self
            .mcp_registry
            .presets
            .iter()
            .map(|(id, preset)| (id.clone(), preset.members.clone()))
            .collect();
        let servers = self.mcp_registry.servers.keys().cloned().collect();
        crate::mcp::resolve_selection(&self.manifest.mcp, &presets, &servers)
    }

    /// Refreshes catalog sequentially from `skills-manager-cli` and re-evaluates local state.
    pub fn refresh_from_skills_manager(&mut self) -> Result<(), AppError> {
        let catalog = load_catalog(self.cli_override.as_deref())?;
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        self.protected_paths = catalog.protected_paths(home.as_deref());
        self.catalog = catalog;
        self.toast = Some("Refreshed catalog and project state".to_string());
        self.refresh_local()
    }

    /// Recomputes `filtered_items` using the status filter and fuzzy search.
    pub fn rebuild_filtered_items(&mut self) {
        let prev_selected = self.selected_item().cloned();
        let mut items = Vec::new();

        let pattern = if self.search_query.is_empty() {
            None
        } else {
            Some(Pattern::new(
                &self.search_query,
                CaseMatching::Ignore,
                Normalization::Smart,
                AtomKind::Fuzzy,
            ))
        };
        let mut scratch = Vec::new();

        // Determine which skills match the active status and search filters.
        let mut matching_skills: BTreeSet<String> = BTreeSet::new();
        for (name, skill) in &self.state.skills {
            let status_ok = match self.status_filter {
                StatusFilter::All => true,
                StatusFilter::ProjectEnabled => skill.status.is_effectively_enabled(),
                StatusFilter::DriftedOrNeedRepair => self.skill_is_drifted(name),
                StatusFilter::Global => skill.is_global,
                StatusFilter::Available => matches!(
                    skill.status,
                    SkillStatus::LibraryOnly | SkillStatus::GlobalOnly
                ),
            };
            if !status_ok {
                continue;
            }

            if let Some(ref pat) = pattern {
                let hay = if let Some(entry) = &skill.catalog_entry {
                    format!(
                        "{name} {} {} {}",
                        entry.description.as_deref().unwrap_or(""),
                        entry.tags.join(" "),
                        entry.presets.join(" ")
                    )
                } else {
                    name.clone()
                };
                if pat
                    .score(Utf32Str::new(&hay, &mut scratch), &mut self.matcher)
                    .is_none()
                {
                    continue;
                }
            }

            matching_skills.insert(name.clone());
        }

        // Presets first, with each preset's matching member skills nested directly beneath it.
        let mut preset_names: Vec<(String, bool)> = self
            .catalog
            .presets
            .iter()
            .map(|p| (p.name.clone(), false))
            .collect();
        for missing in &self.state.missing_presets {
            preset_names.push((missing.clone(), true));
        }

        let mut covered_by_presets: HashSet<String> = HashSet::new();
        for (name, missing) in preset_names {
            let member_skills: Vec<String> = self
                .state
                .preset_members
                .get(&name)
                .map(|members| {
                    members
                        .iter()
                        .filter(|s| matching_skills.contains(*s))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();

            let preset_matches_directly = matches!(
                self.status_filter,
                StatusFilter::All | StatusFilter::ProjectEnabled
            ) && (self.status_filter != StatusFilter::ProjectEnabled
                || self.manifest.presets.enabled.contains(&name))
                && match pattern {
                    None => true,
                    Some(ref pat) => {
                        let desc = self
                            .catalog
                            .find_preset(&name)
                            .and_then(|p| p.description.as_deref())
                            .unwrap_or("");
                        let hay = format!("{name} {desc}");
                        pat.score(Utf32Str::new(&hay, &mut scratch), &mut self.matcher)
                            .is_some()
                    }
                };

            if !preset_matches_directly && member_skills.is_empty() {
                continue;
            }

            items.push(ListItem::Preset {
                name: name.clone(),
                missing,
            });
            covered_by_presets.extend(member_skills.iter().cloned());
            if !self.folded_skill_presets.contains(&name) {
                items.extend(member_skills.into_iter().map(|skill_name| ListItem::Skill {
                    name: skill_name,
                    preset: Some(name.clone()),
                }));
            }
        }

        // Group skills not covered by any preset under the virtual "Other" group.
        let uncovered_skills: Vec<String> = matching_skills
            .into_iter()
            .filter(|name| !covered_by_presets.contains(name))
            .collect();
        if !uncovered_skills.is_empty() {
            items.push(ListItem::VirtualGroup {
                name: "Other".to_string(),
            });
            for name in uncovered_skills {
                items.push(ListItem::Skill { name, preset: None });
            }
        }

        let mcp = self.mcp_selection();
        let row_matches =
            |id: &str, label: &str, matcher: &mut Matcher, scratch: &mut Vec<char>| {
                pattern.as_ref().is_none_or(|pattern| {
                    pattern
                        .score(Utf32Str::new(&format!("{id} {label}"), scratch), matcher)
                        .is_some()
                })
            };
        let mut unmatched_servers: BTreeSet<_> = self
            .mcp_registry
            .servers
            .iter()
            .filter(|(id, server)| {
                let visible = match self.status_filter {
                    StatusFilter::All => true,
                    StatusFilter::ProjectEnabled => mcp.enabled_servers.contains(*id),
                    StatusFilter::Available => !mcp.enabled_servers.contains(*id),
                    StatusFilter::DriftedOrNeedRepair => self
                        .mcp_plan
                        .as_ref()
                        .is_some_and(|plan| plan.is_drifted(id)),
                    StatusFilter::Global => false,
                };
                visible
                    && row_matches(
                        id,
                        server.name.as_deref().unwrap_or(id),
                        &mut self.matcher,
                        &mut scratch,
                    )
            })
            .map(|(id, _)| id.clone())
            .collect();
        if matches!(
            self.status_filter,
            StatusFilter::All | StatusFilter::ProjectEnabled
        ) {
            unmatched_servers.extend(
                mcp.missing_servers
                    .iter()
                    .filter(|id| row_matches(id, id, &mut self.matcher, &mut scratch))
                    .cloned(),
            );
        }
        let mut grouped = BTreeSet::new();
        for (id, preset) in &self.mcp_registry.presets {
            let matching: Vec<_> = preset.members.intersection(&unmatched_servers).collect();
            let show_header = match self.status_filter {
                StatusFilter::All => true,
                StatusFilter::ProjectEnabled => self.manifest.mcp.presets.enabled.contains(id),
                StatusFilter::Available => !self.manifest.mcp.presets.enabled.contains(id),
                _ => false,
            };
            if !matching.is_empty()
                || (show_header
                    && row_matches(
                        id,
                        preset.name.as_deref().unwrap_or(id),
                        &mut self.matcher,
                        &mut scratch,
                    ))
            {
                items.push(ListItem::McpPreset { id: id.clone() });
                grouped.extend(matching.iter().map(|&member| member.clone()));
                if !self.folded_mcp_presets.contains(id) {
                    items.extend(matching.into_iter().map(|id_member| ListItem::McpServer {
                        id: id_member.clone(),
                        preset: Some(id.clone()),
                    }));
                }
            }
        }
        for id in mcp.missing_presets {
            if matches!(
                self.status_filter,
                StatusFilter::All | StatusFilter::ProjectEnabled
            ) && row_matches(&id, &id, &mut self.matcher, &mut scratch)
            {
                items.push(ListItem::McpPreset { id });
            }
        }
        for id in unmatched_servers.difference(&grouped) {
            items.push(ListItem::McpServer {
                id: id.clone(),
                preset: None,
            });
        }
        self.filtered_items = items;
        if let Some(prev) = prev_selected
            && prev.is_selectable()
            && let Some(pos) = self.filtered_items.iter().position(|x| x == &prev)
        {
            self.selected_idx = pos;
        } else if let Some(pos) = self.nearest_selectable_idx(self.selected_idx) {
            self.selected_idx = pos;
        } else {
            self.selected_idx = 0;
        }
        self.refresh_selected_doc_cache();
    }

    fn first_selectable_idx(&self) -> Option<usize> {
        self.filtered_items.iter().position(ListItem::is_selectable)
    }

    fn last_selectable_idx(&self) -> Option<usize> {
        self.filtered_items
            .iter()
            .rposition(ListItem::is_selectable)
    }

    fn nearest_selectable_idx(&self, idx: usize) -> Option<usize> {
        if self.filtered_items.is_empty() {
            return None;
        }
        let clamped = idx.min(self.filtered_items.len() - 1);
        if self.filtered_items[clamped].is_selectable() {
            return Some(clamped);
        }
        self.filtered_items[clamped + 1..]
            .iter()
            .position(ListItem::is_selectable)
            .map(|offset| clamped + 1 + offset)
            .or_else(|| {
                self.filtered_items[..clamped]
                    .iter()
                    .rposition(ListItem::is_selectable)
            })
    }

    pub fn selected_item(&self) -> Option<&ListItem> {
        self.filtered_items
            .get(self.selected_idx)
            .filter(|item| item.is_selectable())
    }

    pub(super) fn preset_is_folded(&self, item: &ListItem) -> Option<bool> {
        match item {
            ListItem::Preset {
                name,
                missing: false,
            } if self
                .state
                .preset_members
                .get(name)
                .is_some_and(|members| !members.is_empty()) =>
            {
                Some(self.folded_skill_presets.contains(name))
            }
            ListItem::McpPreset { id }
                if self
                    .mcp_registry
                    .presets
                    .get(id)
                    .is_some_and(|preset| !preset.members.is_empty()) =>
            {
                Some(self.folded_mcp_presets.contains(id))
            }
            _ => None,
        }
    }

    pub(super) fn fold_selected_preset(&mut self, action: PresetFold) {
        let Some(item) = self.filtered_items.get(self.selected_idx) else {
            return;
        };
        let Some(folded) = self.preset_is_folded(item) else {
            return;
        };
        let collapse = match action {
            PresetFold::Collapse => true,
            PresetFold::Expand => false,
            PresetFold::Toggle => !folded,
        };
        if collapse == folded {
            return;
        }

        let (presets, id) = match item {
            ListItem::Preset { name, .. } => (&mut self.folded_skill_presets, name),
            ListItem::McpPreset { id } => (&mut self.folded_mcp_presets, id),
            _ => return,
        };
        if collapse {
            presets.insert(id.clone());
        } else {
            presets.remove(id);
        }
        self.rebuild_filtered_items();
    }

    pub fn move_selection(&mut self, delta: isize) {
        if delta == 0 || self.filtered_items.is_empty() {
            return;
        }
        let step: isize = if delta > 0 { 1 } else { -1 };
        let mut remaining = delta.unsigned_abs();
        let mut cursor = self.selected_idx as isize;
        let mut last_valid = self
            .filtered_items
            .get(self.selected_idx)
            .is_some_and(ListItem::is_selectable)
            .then_some(self.selected_idx);

        while remaining > 0 {
            cursor += step;
            if cursor < 0 || cursor >= self.filtered_items.len() as isize {
                break;
            }
            let idx = cursor as usize;
            if self.filtered_items[idx].is_selectable() {
                last_valid = Some(idx);
                remaining -= 1;
            }
        }

        if let Some(next) = last_valid
            && next != self.selected_idx
        {
            self.selected_idx = next;
            self.preview_scroll = 0;
            self.refresh_selected_doc_cache();
        }
    }

    pub fn jump_top(&mut self) {
        if let Some(first) = self.first_selectable_idx() {
            self.selected_idx = first;
            self.preview_scroll = 0;
            self.refresh_selected_doc_cache();
        }
    }

    pub fn jump_bottom(&mut self) {
        if let Some(last) = self.last_selectable_idx() {
            self.selected_idx = last;
            self.preview_scroll = 0;
            self.refresh_selected_doc_cache();
        }
    }

    pub fn refresh_selected_doc_cache(&mut self) {
        let Some(ListItem::Skill { name, .. }) = self.selected_item() else {
            return;
        };
        if self
            .cached_skill_doc
            .as_ref()
            .is_some_and(|(cached_name, _)| cached_name == name)
        {
            return;
        }
        let project_skill = self.project_root.join(".agents/skills").join(name);
        let doc = if project_skill.join("SKILL.md").is_file() {
            parse_skill_md(&project_skill)
        } else if let Some(skill) = self.state.skills.get(name)
            && let Some(cat) = &skill.catalog_entry
        {
            parse_skill_md(&cat.path)
        } else {
            SkillDoc::default()
        };
        self.cached_skill_doc = Some((name.clone(), doc));
    }

    /// Reports whether the current session has unsaved actions.
    pub fn has_pending_changes(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(super) fn gitignore_selected(&self) -> bool {
        self.settings_cursor == 0
    }

    pub(super) fn open_status_filter(&mut self) {
        self.search_cursor = None;
        self.modal = ModalState::StatusFilter {
            highlighted: self.status_filter,
        };
    }

    pub(super) fn focus_search(&mut self) {
        self.search_cursor.get_or_insert(self.search_query.len());
    }

    pub(super) fn apply_status_filter(&mut self, filter: StatusFilter) {
        self.status_filter = filter;
        self.modal = ModalState::None;
        self.rebuild_filtered_items();
    }

    pub(super) fn selected_agent(&self) -> Option<&AgentState> {
        self.state.agents.get(self.settings_cursor.checked_sub(1)?)
    }

    pub(super) fn pending_skill_change(&self, name: &str) -> Option<PendingSkillChange> {
        let saved = self.saved_state.as_ref()?;
        match (
            saved.effective_enabled.contains(name),
            self.state.effective_enabled.contains(name),
        ) {
            (false, true) => Some(PendingSkillChange::Enable),
            (true, false) => Some(PendingSkillChange::Disable),
            (true, true) => {
                let saved_links = &saved.skills.get(name)?.desired_links;
                let draft_links = &self.state.skills.get(name)?.desired_links;
                (saved_links != draft_links).then_some(PendingSkillChange::Links)
            }
            (false, false) => None,
        }
    }

    pub(super) fn skill_is_drifted(&self, name: &str) -> bool {
        self.saved_state
            .as_ref()
            .unwrap_or(&self.state)
            .skills
            .get(name)
            .is_some_and(|skill| skill.status.is_drifted_or_repair())
    }

    fn plan_draft(&self, intent: MutationIntent) -> Result<PlannedMutation, AppError> {
        let intent = if let Some(path) = &self.registry_path {
            MutationIntent::Combined {
                skills: Box::new(intent),
                registry_path: path.clone(),
            }
        } else {
            intent
        };
        plan_mutation_with_protected(
            &self.project_root,
            &self.catalog,
            &intent,
            &self.protected_paths,
        )
    }

    /// Previews an action in memory until the user saves the draft.
    pub fn begin_mutation(&mut self, intent: MutationIntent) {
        let mut pending = self.pending.clone();
        pending.push(intent);
        match self.plan_draft(MutationIntent::Batch(pending.clone())) {
            Ok(plan) => {
                let maintenance_requested = pending.iter().any(|intent| {
                    matches!(
                        intent,
                        MutationIntent::Sync { .. }
                            | MutationIntent::UpdateSkills(_)
                            | MutationIntent::UpdateGitignore { .. }
                    )
                });
                if plan.manifest_changed || maintenance_requested || !plan.hard_blockers.is_empty()
                {
                    self.pending = pending;
                    self.saved_state = Some(plan.initial_state);
                } else {
                    self.pending.clear();
                    self.saved_state = None;
                }
                self.update_view(plan.target_manifest, plan.target_state);
                self.toast = None;
            }
            Err(e) => self.toast = Some(format!("Could not stage change: {e}")),
        }
    }

    /// Discards queued actions and reloads the saved settings.
    pub fn discard_pending(&mut self) {
        if self.has_pending_changes() {
            match self.load_saved_view() {
                Ok(()) => {
                    self.pending.clear();
                    self.toast = Some("Discarded unsaved changes".to_string());
                }
                Err(e) => self.toast = Some(format!("Could not reload saved settings: {e}")),
            }
        }
    }

    /// Quits immediately when clean or prompts before discarding a draft.
    pub fn request_quit(&mut self) {
        if self.has_pending_changes() {
            self.modal = ModalState::QuitUnsaved {
                selected: QuitChoice::Save,
            };
        } else {
            self.should_quit = true;
        }
    }

    /// Preflights the complete draft and saves it as a single transaction.
    pub fn save_pending(&mut self) {
        self.save_draft(AfterSave::KeepEditing);
    }

    pub(super) fn save_pending_and_quit(&mut self) {
        self.modal = ModalState::None;
        self.save_draft(AfterSave::Quit);
    }

    fn save_draft(&mut self, after_save: AfterSave) {
        if !self.has_pending_changes() && self.registry_path.is_none() {
            self.toast = Some("No unsaved changes".to_string());
            return;
        }
        let plan = match self.plan_draft(MutationIntent::Batch(self.pending.clone())) {
            Ok(p) => p,
            Err(e) => {
                self.toast = Some(format!("Error: {e}"));
                return;
            }
        };

        if !plan.hard_blockers.is_empty() {
            self.modal = ModalState::HardError {
                title: "Blocked (Cannot Proceed)".to_string(),
                blockers: plan.hard_blockers,
            };
            return;
        }

        if !self.has_pending_changes()
            && !plan
                .mcp
                .as_ref()
                .is_some_and(crate::mcp::plan::Plan::has_changes)
        {
            self.toast = Some("No unsaved changes".to_string());
            return;
        }
        if !plan.confirmable_blockers.is_empty()
            || plan
                .mcp
                .as_ref()
                .is_some_and(crate::mcp::plan::Plan::has_changes)
        {
            self.preview_scroll = 0;
            let blockers = plan.confirmable_blockers.clone();
            self.modal = ModalState::Confirm {
                plan: Box::new(plan),
                blockers,
                revised: false,
                after_save,
            };
            return;
        }

        self.execute_commit(&plan, None, &mut FaultHook::None, after_save);
    }

    /// Confirms the active [`ModalState::Confirm`] dialog and runs Phase 3 under lock.
    pub fn confirm_modal(&mut self) {
        let mut hook = FaultHook::None;
        self.confirm_modal_with_hook(&mut hook);
    }

    #[doc(hidden)]
    pub fn confirm_modal_with_hook(&mut self, hook: &mut FaultHook) {
        let ModalState::Confirm {
            plan,
            blockers,
            after_save,
            ..
        } = std::mem::replace(&mut self.modal, ModalState::None)
        else {
            return;
        };

        let confirmed: HashSet<ConfirmableBlocker> = blockers.into_iter().collect();
        self.execute_commit(&plan, Some(&confirmed), hook, after_save);
    }

    /// Cancels an active confirmation/error/help modal with zero disk writes.
    pub fn cancel_modal(&mut self) {
        self.modal = ModalState::None;
        self.toast = Some("Cancelled (no changes written)".to_string());
    }

    fn execute_commit(
        &mut self,
        plan: &PlannedMutation,
        confirmed: Option<&HashSet<ConfirmableBlocker>>,
        hook: &mut FaultHook,
        after_save: AfterSave,
    ) {
        match commit_mutation_with_hook(
            &self.project_root,
            &self.catalog,
            plan,
            confirmed,
            false,
            &self.protected_paths,
            hook,
        ) {
            Ok(CommitOutcome::Applied(summary)) => {
                self.pending.clear();
                if after_save == AfterSave::Quit {
                    self.should_quit = true;
                    return;
                }
                if let Err(e) = self.refresh_local() {
                    self.toast = Some(format!("Applied, but refresh failed: {e}"));
                    return;
                }
                let count = summary.copied_or_updated.len()
                    + summary.adopted.len()
                    + summary.repaired_links.len()
                    + summary.removed.len();
                let msg = if !summary.mcp_actions.is_empty() {
                    format!(
                        "Applied {} MCP action(s) and reconciled {count} skill(s)",
                        summary.mcp_actions.len()
                    )
                } else if count > 0 && summary.gitignore_updated {
                    format!("Applied changes to {count} skill(s) and updated .gitignore")
                } else if count > 0 {
                    format!("Applied changes to {count} skill(s)")
                } else if summary.gitignore_updated {
                    "Updated .gitignore".to_string()
                } else if summary.gitignore_removed {
                    "Removed managed block from .gitignore".to_string()
                } else if summary.manifest_written {
                    "Updated .agent-companion.toml".to_string()
                } else {
                    "Already in sync".to_string()
                };
                self.toast = Some(msg);
            }
            Ok(CommitOutcome::HardBlocked(blockers)) => {
                let stale = blockers
                    .iter()
                    .any(|b| matches!(b, HardBlocker::StaleSnapshot { .. }));
                if stale {
                    let _ = self.refresh_local();
                }
                self.modal = ModalState::HardError {
                    title: "Blocked (Cannot Proceed)".to_string(),
                    blockers,
                };
            }
            Ok(CommitOutcome::NeedsConfirmation {
                plan: new_plan,
                blockers: new_blockers,
                revised,
            }) => {
                self.preview_scroll = 0;
                self.modal = ModalState::Confirm {
                    plan: new_plan,
                    blockers: new_blockers,
                    revised,
                    after_save,
                };
                if revised {
                    self.toast = Some(
                        "Disk changed during confirmation; review revised warnings before confirming"
                            .to_string(),
                    );
                }
            }
            Err(e) => {
                self.toast = Some(format!("Commit failed: {e}"));
                let _ = self.refresh_local();
            }
            Ok(CommitOutcome::Partial {
                summary,
                pending,
                error,
            }) => {
                if summary.manifest_written {
                    self.pending.clear();
                    self.pending.push(MutationIntent::Sync { update: false });
                }
                let _ = self.refresh_local();
                self.preview_scroll = 0;
                self.modal = ModalState::Partial {
                    summary: Box::new(summary),
                    pending,
                    error,
                };
            }
        }
    }
}
