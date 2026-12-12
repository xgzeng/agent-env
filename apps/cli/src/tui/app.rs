//! TUI application state, filtering, nucleo-matcher search, and immediate-apply workflow.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config as MatcherConfig, Matcher, Utf32Str};

use agent_env::blocker::{ConfirmableBlocker, HardBlocker};
use agent_env::config::Manifest;
use agent_env::engine::exec::{CommitOutcome, FaultHook, commit_mutation_with_hook};
use agent_env::engine::plan::{DraftSnapshot, MutationIntent, PlannedMutation};
use agent_env::engine::{ExecutionSummary, ProjectState};
use agent_env::hash::{SkillDoc, parse_skill_md};
pub use agent_env::library::StatusFilter;
use agent_env::library::{self, Kind, Row, Rows, Snapshot};
use agent_env::mcp::registry::Registry;
use agent_env::skills_manager::{Catalog, load_catalog};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    List,
    Preview,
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

pub(super) enum SelectedTarget {
    PairedPreset { skill_name: String, mcp_id: String },
    Item { kind: Kind, id: String },
}

impl ListItem {
    /// Returns whether this row can be selected by the list cursor.
    #[must_use]
    pub fn is_selectable(&self) -> bool {
        !matches!(self, Self::VirtualGroup { .. })
    }

    pub(super) fn target(&self) -> Option<SelectedTarget> {
        match self {
            Self::Preset {
                name,
                mcp_id: Some(mcp_id),
                ..
            } => Some(SelectedTarget::PairedPreset {
                skill_name: name.clone(),
                mcp_id: mcp_id.clone(),
            }),
            Self::Preset { name, .. } => Some(SelectedTarget::Item {
                kind: Kind::SkillPreset,
                id: name.clone(),
            }),
            Self::Skill { name, .. } => Some(SelectedTarget::Item {
                kind: Kind::Skill,
                id: name.clone(),
            }),
            Self::McpPreset { id } => Some(SelectedTarget::Item {
                kind: Kind::McpPreset,
                id: id.clone(),
            }),
            Self::McpServer { id, .. } => Some(SelectedTarget::Item {
                kind: Kind::McpServer,
                id: id.clone(),
            }),
            Self::VirtualGroup { .. } => None,
        }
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
    },
    HardError {
        title: String,
        blockers: Vec<HardBlocker>,
    },
    Partial {
        summary: Box<ExecutionSummary>,
        pending: Vec<String>,
        error: String,
    },
    Help,
}

pub struct AppState {
    pub project_root: PathBuf,
    pub cli_override: Option<PathBuf>,
    pub protected_paths: Vec<PathBuf>,
    pub catalog: Catalog,
    pub manifest: Manifest,
    pub state: ProjectState,
    pub view_mode: ViewMode,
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
    snapshot: DraftSnapshot,
    reload_required: bool,
    uses_skills_manager: bool,
    pub library: Rows,
    registry_readable: bool,
    pub(super) registry_path: Option<PathBuf>,
    pub(super) mcp_registry: Registry,
    pub(super) mcp_plan: Option<agent_env::mcp::plan::Plan>,
    matcher: Matcher,
}

struct FuzzyFilter<'a> {
    pattern: Option<Pattern>,
    matcher: &'a mut Matcher,
    scratch: Vec<char>,
}

impl<'a> FuzzyFilter<'a> {
    fn new(query: &str, matcher: &'a mut Matcher) -> Self {
        let pattern = (!query.is_empty()).then(|| {
            Pattern::new(
                query,
                CaseMatching::Ignore,
                Normalization::Smart,
                AtomKind::Fuzzy,
            )
        });
        Self {
            pattern,
            matcher,
            scratch: Vec::new(),
        }
    }

    fn matches(&mut self, haystack: &str) -> bool {
        self.pattern.as_ref().is_none_or(|pattern| {
            pattern
                .score(Utf32Str::new(haystack, &mut self.scratch), self.matcher)
                .is_some()
        })
    }

    fn matches_mcp(
        &mut self,
        id: &str,
        label: &str,
        description: Option<&str>,
        extra: &str,
    ) -> bool {
        if self.pattern.is_none() {
            return true;
        }
        let hay = format!("{id} {label} {} {extra}", description.unwrap_or(""));
        self.matches(&hay)
    }
}

impl AppState {
    /// Initializes TUI state from `project_root` and `catalog`.
    pub fn new(
        project_root: &Path,
        catalog: Catalog,
        cli_override: Option<PathBuf>,
    ) -> anyhow::Result<Self> {
        let protected = catalog.default_protected_paths();
        Self::with_inputs(
            project_root,
            catalog,
            cli_override,
            protected,
            Some(agent_env::mcp::commands::registry_path()?),
        )
    }

    /// Initializes TUI state with explicit `protected_paths` (for deterministic tests).
    pub fn new_with_protected(
        project_root: &Path,
        catalog: Catalog,
        cli_override: Option<PathBuf>,
        protected_paths: Vec<PathBuf>,
    ) -> anyhow::Result<Self> {
        Self::with_inputs(project_root, catalog, cli_override, protected_paths, None)
    }

    fn with_inputs(
        project_root: &Path,
        catalog: Catalog,
        cli_override: Option<PathBuf>,
        protected_paths: Vec<PathBuf>,
        registry_path: Option<PathBuf>,
    ) -> anyhow::Result<Self> {
        let snapshot = DraftSnapshot::load(
            project_root,
            &catalog,
            registry_path.as_deref(),
            &protected_paths,
        )?;
        let plan = snapshot.draft(&catalog, &[], &protected_paths)?;
        let registry = snapshot
            .registry()
            .and_then(agent_env::mcp::registry::RegistryLoad::registry);
        let registry_readable = snapshot.registry().is_none() || registry.is_some();
        let mcp_registry = registry.cloned().unwrap_or_default();

        let mut app = Self {
            project_root: project_root.to_path_buf(),
            cli_override,
            protected_paths,
            catalog,
            registry_readable,
            library: Rows::new(),
            manifest: plan.initial_manifest,
            state: plan.initial_state,
            view_mode: ViewMode::List,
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
            reload_required: false,
            uses_skills_manager: registry_path.is_some(),
            registry_path,
            mcp_registry,
            mcp_plan: plan.mcp,
            matcher: Matcher::new(MatcherConfig::DEFAULT),
        };
        app.rebuild_library();
        Ok(app)
    }

    /// Re-evaluates manifest, ledger, and filesystem state without spawning Skills Manager CLI.
    pub fn refresh_local(&mut self) -> anyhow::Result<()> {
        self.reload(
            self.catalog.clone(),
            self.protected_paths.clone(),
            self.registry_path.clone(),
        )
    }

    fn reload_inputs(&mut self) -> anyhow::Result<()> {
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
    ) -> anyhow::Result<()> {
        let snapshot =
            DraftSnapshot::load(&self.project_root, &catalog, path.as_deref(), &protected)?;
        let plan = snapshot.draft(&catalog, &[], &protected)?;
        self.mcp_registry = snapshot
            .registry()
            .and_then(agent_env::mcp::registry::RegistryLoad::registry)
            .cloned()
            .unwrap_or_default();
        self.registry_readable = snapshot.registry().is_none_or(|r| r.registry().is_some());
        self.catalog = catalog;
        self.protected_paths = protected;
        self.registry_path = path;
        self.snapshot = snapshot;
        self.reload_required = false;
        self.toast = plan
            .hard_blockers
            .first()
            .map(ToString::to_string)
            .or_else(|| plan.warnings.first().cloned());
        self.manifest = plan.target_manifest;
        self.state = plan.target_state;
        self.mcp_plan = plan.mcp;
        self.cached_skill_doc = None;
        self.rebuild_library();
        Ok(())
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

    pub(super) fn mcp_selection(&self) -> agent_env::mcp::McpSelection {
        self.mcp_registry.selection(&self.manifest, &self.catalog)
    }

    /// Refreshes catalog sequentially from `skills-manager-cli` and re-evaluates local state.
    pub fn refresh_from_skills_manager(&mut self) -> anyhow::Result<()> {
        let catalog = load_catalog(self.cli_override.as_deref())?;
        let protected = catalog.default_protected_paths();
        self.reload(catalog, protected, self.registry_path.clone())
    }

    pub(super) fn library_row(&self, kind: Kind, id: &str) -> Option<&Row> {
        self.library.get(&kind)?.get(id)
    }

    fn rebuild_library(&mut self) {
        let snapshot = Snapshot {
            manifest: &self.manifest,
            state: &self.state,
        };
        self.library = library::rows(
            &self.catalog,
            self.registry_readable.then_some(&self.mcp_registry),
            snapshot,
            snapshot,
            self.mcp_plan.as_ref(),
            &[],
        );
        self.rebuild_filtered_items();
    }

    /// Applies search and filters to the current Library snapshot.
    pub fn rebuild_filtered_items(&mut self) {
        let prev_selected = self.selected_item().cloned();
        let mut items = Vec::new();
        let mut filter = FuzzyFilter::new(&self.search_query, &mut self.matcher);

        let matching_skills = Self::matching_skills(
            &self.library,
            &self.catalog,
            self.status_filter,
            &mut filter,
        );
        let matching_servers = Self::matching_mcp_servers(
            &self.library,
            &self.mcp_registry,
            self.status_filter,
            &mut filter,
        );
        let pairs = Self::collect_preset_pairs(&self.library, &self.mcp_registry);
        let paired_mcp_ids: BTreeSet<&String> = pairs.values().collect();

        Self::append_skill_presets(
            &self.library,
            &self.catalog,
            &self.state,
            &self.mcp_registry,
            self.status_filter,
            &self.folded_skill_presets,
            &pairs,
            &matching_skills,
            &matching_servers,
            &mut filter,
            &mut items,
        );
        Self::append_standalone_mcp_presets(
            &self.library,
            &self.mcp_registry,
            self.status_filter,
            &self.folded_mcp_presets,
            &paired_mcp_ids,
            &matching_servers,
            &mut filter,
            &mut items,
        );
        Self::append_other_group(
            &self.catalog,
            &self.state,
            &self.mcp_registry,
            matching_skills,
            &matching_servers,
            &mut items,
        );

        self.filtered_items = items;
        self.restore_selection(prev_selected);
    }

    fn matching_skills(
        library: &Rows,
        catalog: &Catalog,
        status_filter: StatusFilter,
        filter: &mut FuzzyFilter<'_>,
    ) -> BTreeSet<String> {
        let mut matching = BTreeSet::new();
        for (name, row) in library.get(&Kind::Skill).into_iter().flatten() {
            if !row.matches(status_filter) {
                continue;
            }
            if filter.pattern.is_some() {
                let hay = catalog.find_skill(name).map_or_else(
                    || name.clone(),
                    |entry| {
                        format!(
                            "{name} {} {} {}",
                            entry.description.as_deref().unwrap_or(""),
                            entry.tags.join(" "),
                            entry.presets.join(" ")
                        )
                    },
                );
                if !filter.matches(&hay) {
                    continue;
                }
            }
            matching.insert(name.clone());
        }
        matching
    }

    fn matching_mcp_servers(
        library: &Rows,
        mcp_registry: &Registry,
        status_filter: StatusFilter,
        filter: &mut FuzzyFilter<'_>,
    ) -> BTreeSet<String> {
        library
            .get(&Kind::McpServer)
            .into_iter()
            .flatten()
            .filter(|(id, row)| {
                if !row.matches(status_filter) {
                    return false;
                }
                let preset_names = mcp_registry
                    .presets
                    .iter()
                    .filter(|(_, preset)| preset.members.contains(*id))
                    .map(|(preset_id, preset)| preset.display_name(preset_id))
                    .collect::<Vec<_>>()
                    .join(" ");
                filter.matches_mcp(id, &row.label, row.description.as_deref(), &preset_names)
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Pairs defined skill presets with defined MCP presets sharing the exact same display name.
    fn collect_preset_pairs(library: &Rows, mcp_registry: &Registry) -> BTreeMap<String, String> {
        mcp_registry
            .presets
            .iter()
            .filter_map(|(id, preset)| {
                let name = preset.display_name(id);
                library
                    .get(&Kind::SkillPreset)?
                    .get(name)?
                    .defined
                    .then(|| (name.to_owned(), id.clone()))
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn append_skill_presets(
        library: &Rows,
        catalog: &Catalog,
        state: &ProjectState,
        mcp_registry: &Registry,
        status_filter: StatusFilter,
        folded: &HashSet<String>,
        pairs: &BTreeMap<String, String>,
        matching_skills: &BTreeSet<String>,
        matching_servers: &BTreeSet<String>,
        filter: &mut FuzzyFilter<'_>,
        items: &mut Vec<ListItem>,
    ) {
        let mut preset_names: Vec<(String, bool)> = catalog
            .presets
            .iter()
            .map(|p| (p.name.clone(), false))
            .collect();
        preset_names.extend(
            library
                .get(&Kind::SkillPreset)
                .into_iter()
                .flatten()
                .filter(|(_, row)| !row.defined)
                .map(|(id, _)| (id.clone(), true)),
        );

        for (name, missing) in preset_names {
            let mcp_pair_id = (!missing).then(|| pairs.get(&name)).flatten().cloned();
            let member_skills: Vec<String> = state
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
                .and_then(|id| mcp_registry.presets.get(id))
                .map(|preset| {
                    preset
                        .members
                        .intersection(matching_servers)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();

            let preset_matches_directly = library[&Kind::SkillPreset][&name].matches(status_filter)
                && (filter.pattern.is_none() || {
                    let desc = catalog
                        .find_preset(&name)
                        .and_then(|p| p.description.as_deref())
                        .unwrap_or("");
                    filter.matches(&format!("{name} {desc}"))
                });
            let mcp_pair_matches_directly = mcp_pair_id.as_ref().is_some_and(|id| {
                let row = &library[&Kind::McpPreset][id];
                row.matches(status_filter)
                    && filter.matches_mcp(id, &row.label, row.description.as_deref(), "")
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
            if !folded.contains(&name) {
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
    }

    #[allow(clippy::too_many_arguments)]
    fn append_standalone_mcp_presets(
        library: &Rows,
        mcp_registry: &Registry,
        status_filter: StatusFilter,
        folded: &HashSet<String>,
        paired_mcp_ids: &BTreeSet<&String>,
        matching_servers: &BTreeSet<String>,
        filter: &mut FuzzyFilter<'_>,
        items: &mut Vec<ListItem>,
    ) {
        for (id, preset) in &mcp_registry.presets {
            if paired_mcp_ids.contains(id) {
                continue;
            }
            let matching: Vec<_> = preset.members.intersection(matching_servers).collect();
            let row = &library[&Kind::McpPreset][id];
            if !matching.is_empty()
                || (row.matches(status_filter)
                    && filter.matches_mcp(
                        id,
                        preset.display_name(id),
                        row.description.as_deref(),
                        "",
                    ))
            {
                items.push(ListItem::McpPreset { id: id.clone() });
                if !folded.contains(id) {
                    items.extend(matching.into_iter().map(|id_member| ListItem::McpServer {
                        id: id_member.clone(),
                        preset: Some(id.clone()),
                    }));
                }
            }
        }
        for (id, row) in library.get(&Kind::McpPreset).into_iter().flatten() {
            if !row.defined && row.matches(status_filter) && filter.matches_mcp(id, id, None, "") {
                items.push(ListItem::McpPreset { id: id.clone() });
            }
        }
    }

    fn append_other_group(
        catalog: &Catalog,
        state: &ProjectState,
        mcp_registry: &Registry,
        matching_skills: BTreeSet<String>,
        matching_servers: &BTreeSet<String>,
        items: &mut Vec<ListItem>,
    ) {
        let mut covered_by_presets: HashSet<&String> = HashSet::new();
        for p in &catalog.presets {
            if let Some(members) = state.preset_members.get(&p.name) {
                covered_by_presets.extend(members);
            }
        }
        let mut grouped_servers = BTreeSet::new();
        for preset in mcp_registry.presets.values() {
            grouped_servers.extend(preset.members.iter().cloned());
        }
        let uncovered_skills: Vec<String> = matching_skills
            .into_iter()
            .filter(|name| !covered_by_presets.contains(name))
            .collect();
        let uncovered_servers: Vec<String> = matching_servers
            .difference(&grouped_servers)
            .cloned()
            .collect();
        if !uncovered_skills.is_empty() || !uncovered_servers.is_empty() {
            items.push(ListItem::VirtualGroup {
                name: "Other".to_string(),
            });
            items.extend(
                uncovered_skills
                    .into_iter()
                    .map(|name| ListItem::Skill { name, preset: None }),
            );
            items.extend(
                uncovered_servers
                    .into_iter()
                    .map(|id| ListItem::McpServer { id, preset: None }),
            );
        }
    }

    fn restore_selection(&mut self, prev_selected: Option<ListItem>) {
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

    pub(super) fn select_index(&mut self, index: usize) {
        self.selected_idx = index;
        self.preview_scroll = 0;
        self.refresh_selected_doc_cache();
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
            self.select_index(next);
        }
    }

    pub fn jump_top(&mut self) {
        if let Some(first) = self.first_selectable_idx() {
            self.select_index(first);
        }
    }

    pub fn jump_bottom(&mut self) {
        if let Some(last) = self.last_selectable_idx() {
            self.select_index(last);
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

    pub(super) fn toggle_agent_at(&mut self, index: usize) {
        let Some(agent) = self.state.agents.get(index) else {
            return;
        };
        let key = agent.key.clone();
        let intent = if agent.project_disabled {
            MutationIntent::EnableAgents(vec![key])
        } else {
            MutationIntent::DisableAgents(vec![key])
        };
        self.apply_change(intent);
    }

    pub(super) fn toggle_gitignore(&mut self) {
        self.apply_change(MutationIntent::SetGitignore {
            enabled: !self.manifest.gitignore,
        });
    }

    pub(super) fn skill_is_drifted(&self, name: &str) -> bool {
        self.library_row(Kind::Skill, name)
            .is_some_and(|r| r.repair)
    }

    /// Applies one UI operation immediately or opens a confirmation modal if required.
    pub fn apply_change(&mut self, intent: MutationIntent) {
        self.apply_change_with_hook(intent, &mut FaultHook::None);
    }

    #[doc(hidden)]
    pub fn apply_change_with_hook(&mut self, intent: MutationIntent, hook: &mut FaultHook) {
        if self.reload_required {
            self.toast = Some("Refresh the project before editing.".into());
            return;
        }
        match self
            .snapshot
            .draft(&self.catalog, &[intent], &self.protected_paths)
        {
            Ok(plan) => self.execute_commit(&plan, None, hook),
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
        self.mcp_registry.replace_uuid_labels(message)
    }

    fn resolve_mcp_label<'a>(
        &'a self,
        registry_name: Option<&'a str>,
        kind: Kind,
        id: &str,
        unnamed: &'static str,
        unavailable: &'static str,
    ) -> &'a str {
        registry_name.unwrap_or_else(|| {
            self.library_row(kind, id).map_or(unnamed, |row| {
                if Registry::is_uuid_like(&row.label) {
                    unavailable
                } else {
                    row.label.as_str()
                }
            })
        })
    }

    pub(super) fn mcp_server_name(&self, id: &str) -> &str {
        self.resolve_mcp_label(
            self.mcp_registry
                .servers
                .get(id)
                .and_then(|s| s.name.as_deref()),
            Kind::McpServer,
            id,
            "Unnamed server",
            "Unavailable MCP server",
        )
    }

    pub(super) fn mcp_preset_name(&self, id: &str) -> &str {
        self.resolve_mcp_label(
            self.mcp_registry
                .presets
                .get(id)
                .and_then(|p| p.name.as_deref()),
            Kind::McpPreset,
            id,
            "Unnamed preset",
            "Unavailable MCP preset",
        )
    }

    pub(super) fn toggle_selected(&mut self) {
        let Some(target) = self.selected_item().and_then(ListItem::target) else {
            return;
        };
        match target {
            SelectedTarget::PairedPreset { skill_name, mcp_id } => {
                if let (Some(s), Some(m)) = (
                    self.library_row(Kind::SkillPreset, &skill_name),
                    self.library_row(Kind::McpPreset, &mcp_id),
                ) && s.editable
                    && m.editable
                {
                    let both_enabled = s.draft.enabled && m.draft.enabled;
                    self.apply_preset_pair(skill_name, mcp_id, Some(!both_enabled));
                }
            }
            SelectedTarget::Item { kind, id } => {
                if let Some(row) = self.library_row(kind, &id)
                    && row.editable
                {
                    self.apply_item(kind, id, Some(!row.draft.enabled));
                }
            }
        }
    }

    pub(super) fn sync_selected(&mut self) {
        let Some(target) = self.selected_item().and_then(ListItem::target) else {
            return;
        };
        let can_sync = match &target {
            SelectedTarget::PairedPreset { skill_name, mcp_id } => {
                self.library_row(Kind::SkillPreset, skill_name)
                    .is_some_and(Row::can_sync)
                    || self
                        .library_row(Kind::McpPreset, mcp_id)
                        .is_some_and(Row::can_sync)
            }
            SelectedTarget::Item { kind, id } => {
                self.library_row(*kind, id).is_some_and(Row::can_sync)
            }
        };
        if !can_sync {
            self.toast = Some("The selected item has no deployment to repair.".into());
            return;
        }
        if let Err(error) = self.refresh_local() {
            self.toast = Some(format!("Could not refresh the item: {error}"));
            return;
        }
        match target {
            SelectedTarget::PairedPreset { skill_name, mcp_id } => {
                self.apply_preset_pair(skill_name, mcp_id, None);
            }
            SelectedTarget::Item { kind, id } => self.apply_item(kind, id, None),
        }
    }

    /// Closes the terminal interface.
    pub fn request_quit(&mut self) {
        self.should_quit = true;
    }

    /// Confirms the active [`ModalState::Confirm`] dialog and runs Phase 3 under lock.
    pub fn confirm_modal(&mut self) {
        let mut hook = FaultHook::None;
        self.confirm_modal_with_hook(&mut hook);
    }

    #[doc(hidden)]
    pub fn confirm_modal_with_hook(&mut self, hook: &mut FaultHook) {
        let ModalState::Confirm { plan, blockers, .. } =
            std::mem::replace(&mut self.modal, ModalState::None)
        else {
            return;
        };

        let confirmed: HashSet<ConfirmableBlocker> = blockers.into_iter().collect();
        self.execute_commit(&plan, Some(&confirmed), hook);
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
                self.reload_required = true;
                if let Err(e) = self.reload_inputs() {
                    self.toast = Some(format!("Applied. Refresh the project to continue: {e}"));
                    return;
                }
                let msg = format_applied_toast(&summary);
                self.toast = Some(match self.toast.take() {
                    Some(warning) => format!("{msg}. {warning}"),
                    None => msg,
                });
            }
            Ok(CommitOutcome::HardBlocked(blockers)) => {
                if blockers.iter().any(HardBlocker::is_stale)
                    && let Err(reason) = self.reload_inputs()
                {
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

fn format_applied_toast(summary: &ExecutionSummary) -> String {
    let count = summary.copied_or_updated.len()
        + summary.adopted.len()
        + summary.repaired_links.len()
        + summary.removed.len();
    if !summary.mcp_actions.is_empty() {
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
    }
}
