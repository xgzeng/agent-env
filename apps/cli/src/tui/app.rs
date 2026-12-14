//! TUI application state, filtering, nucleo-matcher search, and immediate-apply workflow.

use std::collections::{BTreeSet, HashSet};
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
use agent_env::mcp::health::{HealthEntry, HealthMonitor};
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
    },
    VirtualGroup {
        name: String,
    },
    Skill {
        name: String,
        preset: Option<String>,
    },
    McpServer {
        id: String,
        preset: Option<String>,
    },
}

impl ListItem {
    /// Returns whether this row can be selected by the list cursor.
    #[must_use]
    pub fn is_selectable(&self) -> bool {
        !matches!(self, Self::VirtualGroup { .. })
    }

    pub(super) fn target(&self) -> Option<(Kind, String)> {
        match self {
            Self::Preset { name, .. } => Some((Kind::Preset, name.clone())),
            Self::Skill { name, .. } => Some((Kind::Skill, name.clone())),
            Self::McpServer { id, .. } => Some((Kind::McpServer, id.clone())),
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
    folded_presets: HashSet<String>,
    pub preview_scroll: u16,
    pub cached_skill_doc: Option<(String, SkillDoc)>,
    pub modal: ModalState,
    pub toast: Option<String>,
    pub should_quit: bool,
    snapshot: DraftSnapshot,
    reload_required: bool,
    uses_skills_manager: bool,
    pub library: Rows,
    pub(super) registry_path: Option<PathBuf>,
    pub(super) mcp_registry: Registry,
    pub(super) mcp_plan: Option<agent_env::mcp::plan::Plan>,
    mcp_health: HealthMonitor,
    auto_check_mcp: bool,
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
        let mcp_registry = registry.cloned().unwrap_or_default();

        let mut app = Self {
            project_root: project_root.to_path_buf(),
            cli_override,
            protected_paths,
            catalog,
            library: Rows::new(),
            manifest: plan.initial_manifest,
            state: plan.initial_state,
            view_mode: ViewMode::List,
            search_cursor: None,
            search_query: String::new(),
            status_filter: StatusFilter::All,
            filtered_items: Vec::new(),
            selected_idx: 0,
            folded_presets: HashSet::new(),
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
            mcp_health: HealthMonitor::default(),
            auto_check_mcp: false,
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
        if self.auto_check_mcp {
            self.sync_mcp_health_checks(false);
        }
        Ok(())
    }

    /// Enables automatic background availability checks for enabled MCP servers in this project.
    pub fn enable_background_mcp_health(&mut self) {
        self.auto_check_mcp = true;
        self.sync_mcp_health_checks(false);
    }

    #[cfg(test)]
    pub fn set_health_monitor(&mut self, monitor: HealthMonitor) {
        self.mcp_health = monitor;
    }

    /// Drains finished background MCP availability checks without blocking.
    ///
    /// Returns `true` if any server's availability state changed and the UI should redraw.
    pub fn poll_mcp_health(&mut self) -> bool {
        self.mcp_health.drain()
    }

    /// Returns the cached live availability entry for an MCP server if its definition matches.
    #[must_use]
    pub fn mcp_server_health(&self, id: &str) -> Option<&HealthEntry> {
        let server = self.mcp_registry.servers.get(id)?;
        self.mcp_health.get(id, &server.connection)
    }

    /// Prunes deleted server IDs and schedules background checks for currently enabled MCP servers.
    pub fn sync_mcp_health_checks(&mut self, force: bool) -> bool {
        let keep: BTreeSet<String> = self.mcp_registry.servers.keys().cloned().collect();
        self.mcp_health.prune(&keep);
        let selection = self.mcp_selection();
        let targets: Vec<(&str, &agent_env::mcp::registry::Server)> = selection
            .enabled_servers
            .iter()
            .filter_map(|id| {
                self.mcp_registry
                    .servers
                    .get_key_value(id)
                    .map(|(k, v)| (k.as_str(), v))
            })
            .collect();
        if force {
            self.mcp_health.force_check(targets)
        } else {
            self.mcp_health.ensure_checked(targets)
        }
    }

    /// Force-checks the selected MCP server (or preset's MCP servers), else all enabled servers.
    pub fn check_selected_or_enabled_mcp(&mut self) {
        match self.selected_item().cloned() {
            Some(ListItem::McpServer { id, .. }) => {
                if let Some(server) = self.mcp_registry.servers.get(&id).cloned() {
                    let name = self.mcp_server_name(&id).to_owned();
                    self.mcp_health.force_check([(id.as_str(), &server)]);
                    self.toast = Some(format!("Checking MCP server '{name}'…"));
                } else {
                    self.toast = Some("Selected MCP server is missing from registry.".into());
                }
            }
            Some(ListItem::Preset { name, .. }) => {
                let members: Vec<(String, agent_env::mcp::registry::Server)> = self
                    .library_row(Kind::Preset, &name)
                    .and_then(|row| row.preset.as_ref())
                    .into_iter()
                    .flat_map(|preset| preset.mcps.iter())
                    .filter_map(|id| {
                        self.mcp_registry
                            .servers
                            .get(id)
                            .map(|srv| (id.clone(), srv.clone()))
                    })
                    .collect();
                if members.is_empty() {
                    self.check_all_enabled_mcp();
                } else {
                    let count = members.len();
                    self.mcp_health
                        .force_check(members.iter().map(|(id, srv)| (id.as_str(), srv)));
                    self.toast = Some(format!("Checking {count} MCP server(s) in '{name}'…"));
                }
            }
            _ => self.check_all_enabled_mcp(),
        }
    }

    fn check_all_enabled_mcp(&mut self) {
        let count = self
            .mcp_selection()
            .enabled_servers
            .iter()
            .filter(|id| self.mcp_registry.servers.contains_key(*id))
            .count();
        if count == 0 {
            self.toast = Some("No enabled MCP servers to check.".into());
            return;
        }
        self.sync_mcp_health_checks(true);
        self.toast = Some(format!("Checking {count} enabled MCP server(s)…"));
    }

    pub fn set_mcp_registry_path(&mut self, path: PathBuf) {
        self.selected_idx = 0;
        if let Err(error) = self.reload(
            self.catalog.clone(),
            self.protected_paths.clone(),
            Some(path),
        ) {
            self.toast = Some(error.to_string());
        }
    }

    pub(super) fn mcp_selection(&self) -> agent_env::mcp::McpSelection {
        self.mcp_registry.selection(&self.manifest)
    }

    /// Refreshes catalog sequentially from `skills-manager-cli` and re-evaluates local state.
    pub fn refresh_from_skills_manager(&mut self) -> anyhow::Result<()> {
        let catalog = load_catalog(self.cli_override.as_deref())?;
        let protected = catalog.default_protected_paths();
        self.reload(catalog, protected, self.registry_path.clone())?;
        if self.auto_check_mcp {
            self.sync_mcp_health_checks(true);
        }
        Ok(())
    }

    pub(super) fn library_row(&self, kind: Kind, id: &str) -> Option<&Row> {
        self.library.get(&kind)?.get(id)
    }

    pub(super) fn skill_preset_names(&self, skill_name: &str) -> Vec<String> {
        let mut names: Vec<String> = self
            .mcp_registry
            .presets
            .values()
            .filter(|preset| preset.skills.contains(skill_name))
            .map(|preset| preset.name.trim().to_owned())
            .collect();
        names.sort();
        names
    }

    fn rebuild_library(&mut self) {
        let snapshot = Snapshot {
            manifest: &self.manifest,
            state: &self.state,
        };
        self.library = library::rows(
            self.snapshot.registry(),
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
            &self.mcp_registry,
            self.status_filter,
            &mut filter,
        );
        let matching_servers = Self::matching_mcp_servers(
            &self.library,
            &self.mcp_registry,
            self.status_filter,
            &mut filter,
        );

        Self::append_presets(
            &self.library,
            self.status_filter,
            &self.folded_presets,
            &matching_skills,
            &matching_servers,
            &mut filter,
            &mut items,
        );
        Self::append_other_group(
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
        mcp_registry: &Registry,
        status_filter: StatusFilter,
        filter: &mut FuzzyFilter<'_>,
    ) -> BTreeSet<String> {
        let mut matching = BTreeSet::new();
        for (name, row) in library.get(&Kind::Skill).into_iter().flatten() {
            if !row.matches(status_filter) {
                continue;
            }
            if filter.pattern.is_some() {
                let preset_names: Vec<&str> = mcp_registry
                    .presets
                    .values()
                    .filter(|preset| preset.skills.contains(name))
                    .map(|preset| preset.name.trim())
                    .collect();
                let hay = catalog.find_skill(name).map_or_else(
                    || format!("{name} {}", preset_names.join(" ")),
                    |entry| {
                        format!(
                            "{name} {} {} {}",
                            entry.description.as_deref().unwrap_or(""),
                            entry.tags.join(" "),
                            preset_names.join(" ")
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
                    .values()
                    .filter(|preset| preset.mcps.contains(*id))
                    .map(|preset| preset.name.trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                filter.matches_mcp(id, &row.label, row.description.as_deref(), &preset_names)
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn append_presets(
        library: &Rows,
        status_filter: StatusFilter,
        folded: &HashSet<String>,
        matching_skills: &BTreeSet<String>,
        matching_servers: &BTreeSet<String>,
        filter: &mut FuzzyFilter<'_>,
        items: &mut Vec<ListItem>,
    ) {
        for (name, row) in library.get(&Kind::Preset).into_iter().flatten() {
            let missing = !row.defined;
            let member_skills: Vec<String> = row
                .preset
                .as_ref()
                .map(|preset| {
                    preset
                        .skills
                        .intersection(matching_skills)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let member_servers: Vec<String> = row
                .preset
                .as_ref()
                .map(|preset| {
                    preset
                        .mcps
                        .intersection(matching_servers)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();

            let preset_matches_directly = row.matches(status_filter)
                && filter.matches_mcp(
                    row.preset
                        .as_ref()
                        .and_then(|preset| preset.registry_id.as_deref())
                        .unwrap_or(name),
                    &row.label,
                    row.description.as_deref(),
                    "",
                );

            if !preset_matches_directly && member_skills.is_empty() && member_servers.is_empty() {
                continue;
            }

            items.push(ListItem::Preset {
                name: name.clone(),
                missing,
            });
            if !folded.contains(name) {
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

    fn append_other_group(
        mcp_registry: &Registry,
        matching_skills: BTreeSet<String>,
        matching_servers: &BTreeSet<String>,
        items: &mut Vec<ListItem>,
    ) {
        let mut covered_skills: HashSet<&String> = HashSet::new();
        let mut grouped_servers = BTreeSet::new();
        for preset in mcp_registry.presets.values() {
            covered_skills.extend(&preset.skills);
            grouped_servers.extend(preset.mcps.iter().cloned());
        }
        let uncovered_skills: Vec<String> = matching_skills
            .into_iter()
            .filter(|name| !covered_skills.contains(name))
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
            } if self
                .library_row(Kind::Preset, name)
                .and_then(|row| row.preset.as_ref())
                .is_some_and(|preset| !preset.is_empty()) =>
            {
                Some(self.folded_presets.contains(name))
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

        let ListItem::Preset { name, .. } = item else {
            return;
        };
        if collapse {
            self.folded_presets.insert(name.clone());
        } else {
            self.folded_presets.remove(name);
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

    pub(super) fn display_message(&self, message: &str) -> String {
        self.mcp_registry.replace_uuid_labels(message)
    }

    pub(super) fn mcp_server_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.mcp_registry
            .servers
            .get(id)
            .map(|s| s.name.as_str())
            .unwrap_or_else(|| {
                self.library_row(Kind::McpServer, id).map_or_else(
                    || {
                        if Registry::is_uuid_like(id) {
                            "Unavailable MCP server"
                        } else {
                            id
                        }
                    },
                    |row| {
                        if Registry::is_uuid_like(&row.label) {
                            "Unavailable MCP server"
                        } else {
                            row.label.as_str()
                        }
                    },
                )
            })
    }

    pub(super) fn toggle_selected(&mut self) {
        let Some((kind, id)) = self.selected_item().and_then(ListItem::target) else {
            return;
        };
        if let Some(row) = self.library_row(kind, &id)
            && row.editable
        {
            self.apply_item(kind, id, Some(!row.draft.enabled));
        }
    }

    pub(super) fn sync_selected(&mut self) {
        let Some((kind, id)) = self.selected_item().and_then(ListItem::target) else {
            return;
        };
        if !self.library_row(kind, &id).is_some_and(Row::can_sync) {
            self.toast = Some("The selected item has no deployment to repair.".into());
            return;
        }
        if let Err(error) = self.refresh_local() {
            self.toast = Some(format!("Could not refresh the item: {error}"));
            return;
        }
        self.apply_item(kind, id, None);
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
