//! TUI application state, filtering, nucleo-matcher search, and confirmation workflow.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config as MatcherConfig, Matcher, Utf32Str};

use crate::config::Manifest;
use crate::engine::exec::{CommitOutcome, FaultHook, commit_mutation_with_hook};
use crate::engine::plan::{DraftSnapshot, MutationIntent, PlannedMutation};
use crate::engine::{AgentState, ProjectState};
use crate::error::{AppError, ConfirmableBlocker, HardBlocker};
use crate::hash::{SkillDoc, parse_skill_md};
pub use crate::library::StatusFilter;
use crate::library::{self, Kind, Rows, Snapshot};
use crate::skills_manager::{Catalog, load_catalog};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainTab {
    Project,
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
    Edit,
}

impl PendingSkillChange {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Enable => "Pending enable",
            Self::Disable => "Pending disable",
            Self::Edit => "Pending",
            Self::Links => "Pending link changes",
        }
    }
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
        mcp_id: Option<String>,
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
}

/// Whether to keep draft edits if execution is interrupted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterSave {
    KeepEditing,
    Immediate,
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
    snapshot: DraftSnapshot,
    staged_plan: Option<PlannedMutation>,
    reload_required: bool,
    uses_skills_manager: bool,
    pub library: Rows,
    registry_readable: bool,
    saved_manifest: Manifest,
    saved_mcp: Option<crate::mcp::plan::Plan>,
    saved_state: ProjectState,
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
        Self::with_inputs(
            project_root,
            catalog,
            cli_override,
            protected,
            Some(crate::mcp::commands::registry_path()?),
        )
    }

    /// Initializes TUI state with explicit `protected_paths` (for deterministic tests).
    pub fn new_with_protected(
        project_root: &Path,
        catalog: Catalog,
        cli_override: Option<PathBuf>,
        protected_paths: Vec<PathBuf>,
    ) -> Result<Self, AppError> {
        Self::with_inputs(project_root, catalog, cli_override, protected_paths, None)
    }

    fn with_inputs(
        project_root: &Path,
        catalog: Catalog,
        cli_override: Option<PathBuf>,
        protected_paths: Vec<PathBuf>,
        registry_path: Option<PathBuf>,
    ) -> Result<Self, AppError> {
        let snapshot = DraftSnapshot::load(
            project_root,
            &catalog,
            registry_path.as_deref(),
            &protected_paths,
        )?;
        let plan = snapshot.draft(&catalog, &[], &protected_paths)?;
        let registry = snapshot
            .registry()
            .and_then(crate::mcp::registry::RegistryLoad::registry);
        let registry_readable = snapshot.registry().is_none() || registry.is_some();
        let mcp_registry = registry.cloned().unwrap_or_default();
        let manifest = plan.initial_manifest;
        let state = plan.initial_state;

        let mut app = Self {
            project_root: project_root.to_path_buf(),
            cli_override,
            protected_paths,
            catalog,
            saved_manifest: manifest.clone(),
            registry_readable,
            saved_mcp: plan.mcp.clone(),
            library: Rows::new(),
            manifest,
            saved_state: state.clone(),
            state,
            tab: MainTab::Project,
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
            toast: plan
                .hard_blockers
                .first()
                .map(ToString::to_string)
                .or_else(|| plan.warnings.first().cloned()),
            should_quit: false,
            snapshot,
            staged_plan: None,
            reload_required: false,
            uses_skills_manager: registry_path.is_some(),
            pending: Vec::new(),
            registry_path,
            mcp_registry,
            mcp_plan: plan.mcp,
            matcher: Matcher::new(MatcherConfig::DEFAULT),
        };
        app.rebuild_library();
        Ok(app)
    }

    /// Re-evaluates manifest, ledger, and filesystem state without spawning Skills Manager CLI.
    pub fn refresh_local(&mut self) -> Result<(), AppError> {
        self.reload(
            self.catalog.clone(),
            self.protected_paths.clone(),
            self.registry_path.clone(),
        )
    }

    fn reload_inputs(&mut self) -> Result<(), AppError> {
        if self.uses_skills_manager {
            self.refresh_from_skills_manager()
        } else {
            self.refresh_local()
        }
    }

    fn reload(
        &mut self,
        catalog: Catalog,
        protected: Vec<PathBuf>,
        path: Option<PathBuf>,
    ) -> Result<(), AppError> {
        let snapshot =
            DraftSnapshot::load(&self.project_root, &catalog, path.as_deref(), &protected)?;
        let base = snapshot.draft(&catalog, &[], &protected)?;
        let plan = if self.pending.is_empty() {
            base.clone()
        } else {
            snapshot.draft(&catalog, &self.pending, &protected)?
        };
        self.mcp_registry = snapshot
            .registry()
            .and_then(crate::mcp::registry::RegistryLoad::registry)
            .cloned()
            .unwrap_or_default();
        self.registry_readable = snapshot.registry().is_none_or(|r| r.registry().is_some());
        self.catalog = catalog;
        self.protected_paths = protected;
        self.registry_path = path;
        self.snapshot = snapshot;
        self.saved_manifest = base.initial_manifest;
        self.saved_state = base.initial_state;
        self.saved_mcp = base.mcp;
        self.reload_required = false;
        self.publish(plan, self.pending.clone());
        Ok(())
    }

    fn publish(&mut self, plan: PlannedMutation, mut edits: Vec<MutationIntent>) {
        if !plan.retains_edits(&edits) {
            edits.clear();
        }
        self.staged_plan = (!edits.is_empty()).then(|| plan.clone());
        self.pending = edits;
        self.toast = plan
            .hard_blockers
            .first()
            .map(ToString::to_string)
            .or_else(|| plan.warnings.first().cloned());
        self.manifest = plan.target_manifest;
        self.state = plan.target_state;
        self.mcp_plan = plan.mcp;
        self.settings_cursor = self.settings_cursor.min(self.state.agents.len());
        self.cached_skill_doc = None;
        self.rebuild_library();
    }

    pub fn set_mcp_registry_path(&mut self, path: PathBuf) {
        if let Err(error) = self.reload(
            self.catalog.clone(),
            self.protected_paths.clone(),
            Some(path),
        ) {
            self.toast = Some(error.to_string());
        }
    }

    pub(super) fn mcp_selection(&self) -> crate::mcp::McpSelection {
        self.mcp_registry.selection(&self.manifest, &self.catalog)
    }

    /// Refreshes catalog sequentially from `skills-manager-cli` and re-evaluates local state.
    pub fn refresh_from_skills_manager(&mut self) -> Result<(), AppError> {
        let catalog = load_catalog(self.cli_override.as_deref())?;
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let protected = catalog.protected_paths(home.as_deref());
        self.reload(catalog, protected, self.registry_path.clone())
    }

    fn rebuild_library(&mut self) {
        self.library = library::rows(
            &self.catalog,
            self.registry_readable.then_some(&self.mcp_registry),
            Snapshot {
                manifest: &self.saved_manifest,
                state: &self.saved_state,
            },
            Snapshot {
                manifest: &self.manifest,
                state: &self.state,
            },
            self.saved_mcp.as_ref(),
            &self.pending,
        );
        self.rebuild_filtered_items();
    }

    /// Applies search and filters to the current Library snapshot.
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
        for (name, row) in self.library.get(&Kind::Skill).into_iter().flatten() {
            if !row.matches(self.status_filter) {
                continue;
            }

            if let Some(ref pat) = pattern {
                let hay = if let Some(entry) = self.catalog.find_skill(name) {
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

        let row_matches = |id: &str,
                           label: &str,
                           description: Option<&str>,
                           extra: &str,
                           matcher: &mut Matcher,
                           scratch: &mut Vec<char>| {
            pattern.as_ref().is_none_or(|pattern| {
                let hay = format!("{id} {label} {} {extra}", description.unwrap_or(""));
                pattern
                    .score(Utf32Str::new(&hay, scratch), matcher)
                    .is_some()
            })
        };
        let unmatched_servers: BTreeSet<_> = self
            .library
            .get(&Kind::McpServer)
            .into_iter()
            .flatten()
            .filter(|(id, row)| {
                let preset_names = self
                    .mcp_registry
                    .presets
                    .iter()
                    .filter(|(_, preset)| preset.members.contains(*id))
                    .map(|(preset_id, preset)| preset.name.as_deref().unwrap_or(preset_id.as_str()))
                    .collect::<Vec<_>>()
                    .join(" ");
                row.matches(self.status_filter)
                    && row_matches(
                        id,
                        &row.label,
                        row.description.as_deref(),
                        &preset_names,
                        &mut self.matcher,
                        &mut scratch,
                    )
            })
            .map(|(id, _)| id.clone())
            .collect();

        // Pair defined skill presets with defined MCP presets sharing the exact same display name.
        let pairs: BTreeMap<String, String> = self
            .mcp_registry
            .presets
            .iter()
            .filter_map(|(id, preset)| {
                let name = preset.name.as_deref().unwrap_or(id.as_str());
                self.library
                    .get(&Kind::SkillPreset)?
                    .get(name)?
                    .defined
                    .then(|| (name.to_owned(), id.clone()))
            })
            .collect();
        let paired_mcp_ids: BTreeSet<&String> = pairs.values().collect();

        // Presets first, with each preset's matching member skills (and paired MCP servers) nested beneath it.
        let mut preset_names: Vec<(String, bool)> = self
            .catalog
            .presets
            .iter()
            .map(|p| (p.name.clone(), false))
            .collect();
        preset_names.extend(
            self.library
                .get(&Kind::SkillPreset)
                .into_iter()
                .flatten()
                .filter(|(_, row)| !row.defined)
                .map(|(id, _)| (id.clone(), true)),
        );

        let mut covered_by_presets: HashSet<String> = HashSet::new();
        for p in &self.catalog.presets {
            if let Some(members) = self.state.preset_members.get(&p.name) {
                covered_by_presets.extend(members.iter().cloned());
            }
        }
        let mut grouped_servers = BTreeSet::new();
        for preset in self.mcp_registry.presets.values() {
            grouped_servers.extend(preset.members.iter().cloned());
        }

        for (name, missing) in preset_names {
            let mcp_pair_id = (!missing).then(|| pairs.get(&name)).flatten().cloned();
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
            let member_servers: Vec<String> = mcp_pair_id
                .as_ref()
                .and_then(|id| self.mcp_registry.presets.get(id))
                .map(|preset| {
                    preset
                        .members
                        .intersection(&unmatched_servers)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();

            let preset_matches_directly = self.library[&Kind::SkillPreset][&name]
                .matches(self.status_filter)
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
            let mcp_pair_matches_directly = mcp_pair_id.as_ref().is_some_and(|id| {
                let row = &self.library[&Kind::McpPreset][id];
                row.matches(self.status_filter)
                    && row_matches(
                        id,
                        &row.label,
                        row.description.as_deref(),
                        "",
                        &mut self.matcher,
                        &mut scratch,
                    )
            });

            if !preset_matches_directly
                && !mcp_pair_matches_directly
                && member_skills.is_empty()
                && member_servers.is_empty()
            {
                continue;
            }

            items.push(ListItem::Preset {
                name: name.clone(),
                missing,
                mcp_id: mcp_pair_id,
            });
            if !self.folded_skill_presets.contains(&name) {
                items.extend(member_skills.into_iter().map(|skill_name| ListItem::Skill {
                    name: skill_name,
                    preset: Some(name.clone()),
                }));
                items.extend(
                    member_servers
                        .into_iter()
                        .map(|server_id| ListItem::McpServer {
                            id: server_id,
                            preset: Some(name.clone()),
                        }),
                );
            }
        }

        let uncovered_skills: Vec<String> = matching_skills
            .into_iter()
            .filter(|name| !covered_by_presets.contains(name))
            .collect();

        for (id, preset) in &self.mcp_registry.presets {
            if paired_mcp_ids.contains(id) {
                continue;
            }
            let matching: Vec<_> = preset.members.intersection(&unmatched_servers).collect();
            let row = &self.library[&Kind::McpPreset][id];
            let show_header = row.matches(self.status_filter);
            if !matching.is_empty()
                || (show_header
                    && row_matches(
                        id,
                        preset.name.as_deref().unwrap_or(id),
                        row.description.as_deref(),
                        "",
                        &mut self.matcher,
                        &mut scratch,
                    ))
            {
                items.push(ListItem::McpPreset { id: id.clone() });
                if !self.folded_mcp_presets.contains(id) {
                    items.extend(matching.into_iter().map(|id_member| ListItem::McpServer {
                        id: id_member.clone(),
                        preset: Some(id.clone()),
                    }));
                }
            }
        }
        for (id, row) in self.library.get(&Kind::McpPreset).into_iter().flatten() {
            if !row.defined
                && row.matches(self.status_filter)
                && row_matches(id, id, None, "", &mut self.matcher, &mut scratch)
            {
                items.push(ListItem::McpPreset { id: id.clone() });
            }
        }
        let uncovered_servers: Vec<_> = unmatched_servers
            .difference(&grouped_servers)
            .cloned()
            .collect();
        if !uncovered_skills.is_empty() || !uncovered_servers.is_empty() {
            items.push(ListItem::VirtualGroup {
                name: "Other".to_string(),
            });
            for name in uncovered_skills {
                items.push(ListItem::Skill { name, preset: None });
            }
            for id in uncovered_servers {
                items.push(ListItem::McpServer { id, preset: None });
            }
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
                mcp_id,
            } if self
                .state
                .preset_members
                .get(name)
                .is_some_and(|members| !members.is_empty())
                || mcp_id.as_ref().is_some_and(|id| {
                    self.mcp_registry
                        .presets
                        .get(id)
                        .is_some_and(|preset| !preset.members.is_empty())
                }) =>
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
        let row = self.library.get(&Kind::Skill)?.get(name)?;
        if !row.pending {
            return None;
        }
        Some(match (row.saved.enabled, row.draft.enabled) {
            (false, true) => PendingSkillChange::Enable,
            (true, false) => PendingSkillChange::Disable,
            _ if row.links_changed => PendingSkillChange::Links,
            _ => PendingSkillChange::Edit,
        })
    }

    pub(super) fn displayed_skill(&self, name: &str) -> &crate::engine::EvaluatedSkill {
        if self.pending_skill_change(name).is_none()
            && let Some(skill) = self.saved_state.skills.get(name)
        {
            return skill;
        }
        self.state
            .skills
            .get(name)
            .unwrap_or_else(|| &self.saved_state.skills[name])
    }

    pub(super) fn skill_is_drifted(&self, name: &str) -> bool {
        self.library
            .get(&Kind::Skill)
            .and_then(|r| r.get(name))
            .is_some_and(|r| r.repair)
    }

    /// Applies one UI operation or opens a confirmation for its exact preflight.
    pub(super) fn apply_change(&mut self, intent: MutationIntent) {
        if self.reload_required {
            self.toast = Some("Refresh the project before editing.".into());
            return;
        }
        match self
            .snapshot
            .draft(&self.catalog, &[intent], &self.protected_paths)
        {
            Ok(plan) => {
                self.execute_commit(&plan, None, &mut FaultHook::None, AfterSave::Immediate)
            }
            Err(error) => self.toast = Some(format!("Could not apply the change: {error}")),
        }
    }

    pub(super) fn apply_item(&mut self, kind: Kind, id: String, enabled: Option<bool>) {
        self.apply_change(MutationIntent::library_item(
            kind,
            id,
            enabled,
            self.registry_path.as_deref(),
        ));
    }

    pub(super) fn apply_preset_pair(
        &mut self,
        skill_name: String,
        mcp_id: String,
        enabled: Option<bool>,
    ) {
        let Some(registry_path) = self.registry_path.clone() else {
            self.toast = Some("MCP registry is unavailable.".into());
            return;
        };
        self.apply_change(MutationIntent::ReconcilePresetPair {
            skill_name,
            mcp_id,
            enabled,
            registry_path,
        });
    }

    pub(super) fn display_message(&self, message: &str) -> String {
        let mut result = String::new();
        for token in
            message.split_inclusive(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        {
            let word = token
                .trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'));
            if Self::looks_like_uuid(word) {
                let label = self
                    .mcp_registry
                    .servers
                    .get(word)
                    .and_then(|server| server.name.as_deref())
                    .or_else(|| {
                        self.mcp_registry
                            .presets
                            .get(word)
                            .and_then(|preset| preset.name.as_deref())
                    })
                    .unwrap_or("unavailable MCP item");
                result.push_str(label);
                result.push_str(&token[word.len()..]);
            } else {
                result.push_str(token);
            }
        }
        result
    }

    pub(super) fn mcp_server_name(&self, id: &str) -> &str {
        self.mcp_registry
            .servers
            .get(id)
            .and_then(|s| s.name.as_deref())
            .unwrap_or_else(|| {
                self.library
                    .get(&Kind::McpServer)
                    .and_then(|rows| rows.get(id))
                    .map_or("Unnamed server", |row| {
                        if Self::looks_like_uuid(&row.label) {
                            "Unavailable MCP server"
                        } else {
                            row.label.as_str()
                        }
                    })
            })
    }

    pub(super) fn mcp_preset_name(&self, id: &str) -> &str {
        self.mcp_registry
            .presets
            .get(id)
            .and_then(|p| p.name.as_deref())
            .unwrap_or_else(|| {
                self.library
                    .get(&Kind::McpPreset)
                    .and_then(|rows| rows.get(id))
                    .map_or("Unnamed preset", |row| {
                        if Self::looks_like_uuid(&row.label) {
                            "Unavailable MCP preset"
                        } else {
                            row.label.as_str()
                        }
                    })
            })
    }

    fn looks_like_uuid(word: &str) -> bool {
        word.len() == 36
            && word.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
    }

    pub(super) fn sync_selected(&mut self) {
        if self.tab != MainTab::Project {
            return;
        }
        if let Some(ListItem::Preset {
            name,
            mcp_id: Some(mcp_id),
            ..
        }) = self.selected_item().cloned()
        {
            let skill_can = self
                .library
                .get(&Kind::SkillPreset)
                .and_then(|items| items.get(&name))
                .is_some_and(crate::library::Row::can_sync);
            let mcp_can = self
                .library
                .get(&Kind::McpPreset)
                .and_then(|items| items.get(&mcp_id))
                .is_some_and(crate::library::Row::can_sync);
            if skill_can || mcp_can {
                if let Err(error) = self.refresh_local() {
                    self.toast = Some(format!("Could not refresh the item: {error}"));
                    return;
                }
                self.apply_preset_pair(name, mcp_id, None);
            } else {
                self.toast = Some("The selected item has no deployment to repair.".into());
            }
            return;
        }
        let (kind, id) = match self.selected_item() {
            Some(ListItem::Preset { name, .. }) => (Kind::SkillPreset, name),
            Some(ListItem::Skill { name, .. }) => (Kind::Skill, name),
            Some(ListItem::McpPreset { id }) => (Kind::McpPreset, id),
            Some(ListItem::McpServer { id, .. }) => (Kind::McpServer, id),
            _ => return,
        };
        if self
            .library
            .get(&kind)
            .and_then(|items| items.get(id))
            .is_some_and(crate::library::Row::can_sync)
        {
            let id = id.clone();
            if let Err(error) = self.refresh_local() {
                self.toast = Some(format!("Could not refresh the item: {error}"));
                return;
            }
            self.apply_item(kind, id, None);
        } else {
            self.toast = Some("The selected item has no deployment to repair.".into());
        }
    }

    /// Previews an action in memory until the user saves the draft.
    pub fn begin_mutation(&mut self, intent: MutationIntent) {
        if self.reload_required {
            self.toast = Some("Reload the project before editing.".into());
            return;
        }
        let mut pending = self.pending.clone();
        pending.push(intent);
        match self
            .snapshot
            .draft(&self.catalog, &pending, &self.protected_paths)
        {
            Ok(plan) => self.publish(plan, pending),
            Err(e) => self.toast = Some(format!("Could not stage change: {e}")),
        }
    }

    /// Closes the terminal interface.
    pub fn request_quit(&mut self) {
        self.should_quit = true;
    }

    /// Preflights the complete draft and saves it as a single transaction.
    pub fn save_pending(&mut self) {
        self.save_draft(AfterSave::KeepEditing, &mut FaultHook::None);
    }

    pub(super) fn save_draft(&mut self, after_save: AfterSave, hook: &mut FaultHook) {
        if !self.has_pending_changes() && self.registry_path.is_none() {
            self.toast = Some("No unsaved changes".to_string());
            return;
        }
        if self.reload_required {
            self.toast = Some("Reload the saved project before saving again.".into());
            return;
        }
        let plan = match self.staged_plan.clone().map_or_else(
            || {
                self.reload_inputs()?;
                self.snapshot
                    .draft(&self.catalog, &[], &self.protected_paths)
            },
            Ok,
        ) {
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

        self.execute_commit(&plan, None, hook, after_save);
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
                self.staged_plan = None;
                self.reload_required = true;
                let reload = self.reload_inputs();
                if let Err(e) = reload {
                    self.toast = Some(format!("Applied. Refresh the project to continue: {e}"));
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
                    "Updated .agent-env.toml".to_string()
                } else {
                    "Already in sync".to_string()
                };
                self.toast = Some(match self.toast.take() {
                    Some(warning) => format!("{msg}. {warning}"),
                    None => msg,
                });
            }
            Ok(CommitOutcome::HardBlocked(blockers)) => {
                let stale = blockers
                    .iter()
                    .any(|b| matches!(b, HardBlocker::StaleSnapshot { .. }));
                if stale && let Err(reason) = self.reload_inputs() {
                    self.reload_required = true;
                    self.toast = Some(format!("Refresh failed: {reason}"));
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
                if revised {
                    if let Err(e) = self.reload_inputs() {
                        self.reload_required = true;
                        self.toast = Some(format!("Could not reload changed project: {e}"));
                        return;
                    }
                    if new_blockers.is_empty() {
                        self.modal = ModalState::None;
                        self.toast = Some(
                            "Project changed on disk. Check the refreshed state and retry the action."
                                .into(),
                        );
                        return;
                    }
                }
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
                let reload = self.reload_inputs();
                self.reload_required = reload.is_err();
                self.toast = Some(match reload {
                    Ok(()) => format!("Commit failed: {e}"),
                    Err(reason) => format!("Commit failed: {e}. Reload failed: {reason}"),
                });
            }
            Ok(CommitOutcome::Partial {
                summary,
                pending,
                error,
            }) => {
                if after_save != AfterSave::Immediate {
                    summary.retain_pending(&mut self.pending);
                }
                self.staged_plan = None;
                if let Err(reason) = self.reload_inputs() {
                    self.reload_required = true;
                    self.toast = Some(format!("Refresh failed: {reason}"));
                }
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
