//! Native desktop project workspace.

mod dialogs;
mod inspector;
mod library;
mod mcp_inspector;
mod paths;
mod presentation;
mod presets;
#[cfg(test)]
#[path = "project/tests.rs"]
mod project_tests;
mod registry;
mod review_diff;
mod sidebar;
mod skills;
mod ui;
mod usage;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_env::mcp::health::HealthMonitor;
use agent_env::project::Request;
use agent_env::project::{ApplyOutcome, Confirmation, Manifest, Project};
use inspector::Detail;
use nsh_base::{button, checkbox, theme};
use nsh_core::desktop::WindowAttributes;
use nsh_core::element::desktop::{
    cancel_quit_request, current_window, on_quit_request, quit, window,
};
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use ui::{
    PRESSABLE, agent_toggle, border, card_surface, divider, project_mark, selection_mark,
    styled_tooltip, workspace_surface,
};

#[native_module("agent-env/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[derive(Clone)]
pub(crate) enum Destination {
    Project(PathBuf),
    Registry(registry::Page),
    Presets,
    Preset(String),
    Skills(skills::Page),
    AddPreset,
    Quit,
}

pub(crate) enum ProjectPrompt {
    Initialize(PathBuf),
    Apply(Confirmation),
}

pub(crate) enum RegistryPrompt {
    Discard(Destination),
    Delete(registry::Delete, registry::Deletion),
    Missing(agent_env::ResourceKind, BTreeSet<String>),
}

#[derive(Default)]
enum ActiveRoute {
    #[default]
    Empty,
    Project {
        project: Box<Project>,
        detail: Option<Detail>,
    },
    Registry,
    Presets,
    Preset(String),
    Skills,
}

#[derive(Default)]
pub(crate) struct Workspace {
    recent: Vec<PathBuf>,
    route: ActiveRoute,
    prompt: Option<ProjectPrompt>,
    message: String,
    mcp_inspector: Option<mcp_inspector::Session>,
    inspect_seq: u64,
    registry: registry::Editor,
    skills: skills::Viewer,
    registry_prompt: Option<RegistryPrompt>,
    registry_text_revision: u64,
    preset_import: Option<presets::ImportSession>,
    preset_import_seq: u64,
    preset_import_notice: Option<String>,
    pub(crate) health: HealthMonitor,
    health_polling: bool,
    pub(crate) usage_cache: usage::UsageCache,
}

impl Workspace {
    pub(crate) fn project(&self) -> Option<&Project> {
        match &self.route {
            ActiveRoute::Project { project, .. } => Some(project),
            _ => None,
        }
    }

    pub(crate) fn project_mut(&mut self) -> Option<&mut Project> {
        match &mut self.route {
            ActiveRoute::Project { project, .. } => Some(project),
            _ => None,
        }
    }

    pub(crate) fn is_registry(&self) -> bool {
        matches!(self.route, ActiveRoute::Registry)
    }

    pub(crate) fn is_presets(&self) -> bool {
        matches!(self.route, ActiveRoute::Presets)
    }

    pub(crate) fn is_preset(&self) -> bool {
        matches!(self.route, ActiveRoute::Preset(_))
    }

    pub(crate) fn active_preset_id(&self) -> Option<&str> {
        match &self.route {
            ActiveRoute::Preset(id) => Some(id.as_str()),
            _ => None,
        }
    }

    pub(crate) fn is_skills(&self) -> bool {
        matches!(self.route, ActiveRoute::Skills)
    }

    pub(crate) fn set_detail(&mut self, next: Option<Detail>) {
        if let ActiveRoute::Project { detail, .. } = &mut self.route {
            *detail = next;
        }
    }

    pub(crate) fn commit_preset_fields(&mut self) {
        if let Some(new_name) = self.registry.commit_preset_fields()
            && matches!(self.route, ActiveRoute::Preset(_))
        {
            self.route = ActiveRoute::Preset(new_name);
        }
    }

    pub(crate) fn request(&mut self, destination: Destination) {
        if self.prompt.is_some() || self.registry_prompt.is_some() || self.preset_import.is_some() {
            return;
        }
        if self.is_preset() {
            self.commit_preset_fields();
        }
        if (self.is_registry() || self.is_preset()) && self.registry.dirty() {
            self.registry_prompt = Some(RegistryPrompt::Discard(destination));
        } else {
            self.navigate(destination);
        }
    }

    pub(crate) fn navigate(&mut self, destination: Destination) {
        if !matches!(destination, Destination::Project(_)) {
            self.mcp_inspector = None;
            self.preset_import_notice = None;
        }
        match destination {
            Destination::Project(path) => self.open(path),
            Destination::Registry(page) => {
                if !self.is_registry() {
                    self.registry.reload();
                }
                self.route = ActiveRoute::Registry;
                self.message.clear();
                self.registry.open(page);
            }
            Destination::Presets => {
                if !self.is_presets() && !self.is_preset() && !self.is_registry() {
                    self.registry.reload();
                }
                if self.skills.catalog().is_none() {
                    self.skills.reload();
                }
                self.route = ActiveRoute::Presets;
                self.message.clear();
            }
            Destination::Preset(id) => {
                if !self.is_preset() && !self.is_presets() && !self.is_registry() {
                    self.registry.reload();
                }
                if self.skills.catalog().is_none() {
                    self.skills.reload();
                }
                self.registry.open_preset(&id);
                self.route = ActiveRoute::Preset(id);
                self.message.clear();
            }
            Destination::Skills(page) => {
                if !self.is_skills() || self.skills.catalog().is_none() {
                    self.skills.reload();
                }
                self.route = ActiveRoute::Skills;
                self.message.clear();
                self.skills.open(page);
            }
            Destination::AddPreset => {
                if let Some(id) = self.registry.add_preset() {
                    if self.skills.catalog().is_none() {
                        self.skills.reload();
                    }
                    self.route = ActiveRoute::Preset(id);
                    self.message.clear();
                } else if self.project().is_none() {
                    self.route = ActiveRoute::Registry;
                } else {
                    self.message = self
                        .registry
                        .error()
                        .unwrap_or("Could not add preset.")
                        .to_owned();
                }
            }
            Destination::Quit => quit(),
        }
    }

    pub(crate) fn confirm_registry_delete(&mut self, item: registry::Delete) {
        if self.registry_prompt.is_none()
            && self.prompt.is_none()
            && !self.registry.stale
            && let Some(preview) = self.registry.deletion(&item)
        {
            self.registry_prompt = Some(RegistryPrompt::Delete(item, preview));
        }
    }

    pub(crate) fn commit_registry_delete(&mut self) -> bool {
        let Some(RegistryPrompt::Delete(item, preview)) = &self.registry_prompt else {
            return false;
        };
        if !preview.references.is_empty() {
            return false;
        }
        let item = item.clone();
        // A changed target or newly dirty draft needs fresh consent. Snapshot::save
        // separately checks the files and server references under the registry lock.
        let unchanged = self.registry.deletion(&item).as_ref() == Some(preview);
        self.registry_prompt = None;
        if !unchanged || !self.registry.delete(&item) {
            self.message =
                "The definition could not be deleted. Reload the registry and review it again."
                    .into();
            return false;
        }
        match item {
            registry::Delete::Server(id) => self.health.invalidate(&id),
            registry::Delete::Preset(id) => {
                let from_preset = self.is_skills()
                    && matches!(&self.skills.page,
                    skills::Page::Skill { origin: skills::Origin::Preset(key), .. } if key == &id);
                if self.active_preset_id() == Some(id.as_str()) || from_preset {
                    self.navigate(Destination::Presets);
                }
            }
        }
        true
    }

    pub(crate) fn apply(&mut self, request: Request) {
        if self.prompt.is_some() {
            return;
        }
        let Some(project) = self.project_mut() else {
            return;
        };
        let result = project.apply(request);
        self.handle_apply(result);
    }

    pub(crate) fn confirm(&mut self) {
        match self.prompt.take() {
            Some(ProjectPrompt::Initialize(root)) => {
                let path = Manifest::path_in(&root);
                self.finish_open(root, Some(path));
            }
            Some(ProjectPrompt::Apply(confirmation)) => {
                if let Some(project) = self.project_mut() {
                    let result = project.confirm(confirmation);
                    self.handle_apply(result);
                }
            }
            None => {}
        }
    }

    fn handle_apply(&mut self, result: Result<ApplyOutcome, String>) {
        match result {
            Ok(ApplyOutcome::Applied) => {
                self.message.clear();
                self.usage_cache.invalidate();
            }
            Ok(ApplyOutcome::Confirm(confirmation)) => {
                self.prompt = Some(ProjectPrompt::Apply(confirmation))
            }
            Err(error) => self.message = error,
        }
    }

    pub(crate) fn cancel(&mut self) {
        self.prompt = None;
    }

    /// Refreshes the active project from disk without applying any repairs.
    ///
    /// Preserves current filters/route, invalidates obsolete health entries, and routes a
    /// disappeared manifest through the initialization open guard without writing to disk.
    pub(crate) fn refresh_active_project(&mut self) {
        let Some(root) = self.project().map(|p| p.root().to_path_buf()) else {
            return;
        };
        match Manifest::exists_in(&root) {
            Ok(false) => {
                self.prompt = Some(ProjectPrompt::Initialize(root));
                self.prune_health();
                return;
            }
            Err(err) => {
                self.message = err.to_string();
                return;
            }
            Ok(true) => {}
        }
        if let Some(project) = self.project_mut() {
            self.message = project.refresh().err().unwrap_or_default();
        }
        self.usage_cache.invalidate();
        self.prune_health();
    }

    /// Saves the active dirty registry/preset draft for a Discard prompt and navigates once on success.
    ///
    /// Returns `true` when the save succeeded and navigation ran; returns `false` when save failed,
    /// keeping the draft intact and staying on the current page.
    pub(crate) fn save_and_continue_discard(&mut self) -> bool {
        let Some(RegistryPrompt::Discard(destination)) = self.registry_prompt.take() else {
            return false;
        };
        let saved = if self.is_preset() {
            self.commit_preset_fields();
            !self.registry.preset_dirty()
        } else {
            let ok = self.registry.save_server();
            if ok {
                self.prune_health();
            }
            ok
        };
        if saved {
            self.usage_cache.invalidate();
            self.navigate(destination);
            true
        } else {
            false
        }
    }

    /// Discards the active dirty draft and navigates to the pending destination.
    pub(crate) fn discard_and_continue(&mut self) -> bool {
        let Some(RegistryPrompt::Discard(destination)) = self.registry_prompt.take() else {
            return false;
        };
        self.navigate(destination);
        true
    }

    fn open(&mut self, path: PathBuf) {
        match Manifest::exists_in(&path) {
            Ok(true) => self.finish_open(path, None),
            Ok(false) => match path.canonicalize() {
                Ok(root) => self.prompt = Some(ProjectPrompt::Initialize(root)),
                Err(e) => self.message = e.to_string(),
            },
            Err(e) => self.message = e.to_string(),
        }
    }

    fn finish_open(&mut self, path: PathBuf, approved_manifest: Option<PathBuf>) {
        match Project::open(&path).and_then(|mut project| {
            project.finish_open(approved_manifest)?;
            Ok(project)
        }) {
            Ok(project) => {
                let index = self
                    .recent
                    .iter()
                    .position(|p| p == project.root() || p == &path)
                    .unwrap_or(0);
                self.recent.retain(|p| p != project.root() && p != &path);
                self.recent.insert(index, project.root().to_owned());
                self.route = ActiveRoute::Project {
                    project: Box::new(project),
                    detail: None,
                };
                self.registry.open(registry::Page::Library);
                self.mcp_inspector = None;
                self.preset_import_notice = None;
                self.usage_cache.invalidate();
                self.message = save_recent_projects(&self.recent).err().unwrap_or_default();
            }
            Err(e) => self.message = e,
        }
    }

    pub(crate) fn remove_recent(&mut self, path: &Path) {
        if self.prompt.is_some() {
            return;
        }
        let recent = self
            .recent
            .iter()
            .filter(|p| *p != path)
            .cloned()
            .collect::<Vec<_>>();
        if let Err(error) = save_recent_projects(&recent) {
            self.message = error;
            return;
        }
        self.recent = recent;
        self.message.clear();
    }

    pub(crate) fn prune_health(&mut self) {
        let mut keep = BTreeSet::new();
        let mut loaded = false;
        if let Some(reg) = self.registry.registry() {
            loaded = true;
            keep.extend(reg.mcp_servers.keys().cloned());
        }
        if let Some(reg) = self.project().and_then(Project::definitions) {
            loaded = true;
            keep.extend(reg.mcp_servers.keys().cloned());
        }
        if loaded {
            self.health.prune(&keep);
        }
    }

    pub(crate) fn sync_view_health_checks(&mut self) -> bool {
        match &self.route {
            ActiveRoute::Project { project, .. } => {
                let targets: Vec<(String, agent_env::mcp::McpServer)> = project
                    .enabled_mcp_servers()
                    .into_iter()
                    .map(|(id, srv)| (id.to_owned(), srv.clone()))
                    .collect();
                self.health
                    .ensure_checked(targets.iter().map(|(id, srv)| (id.as_str(), srv)))
            }
            _ => false,
        }
    }
}

fn save_recent_projects(recent: &[PathBuf]) -> Result<(), String> {
    let json = serde_json::to_string(recent).map_err(|e| e.to_string())?;
    Storage::set_item("recent_projects", json).map_err(|e| e.to_string())
}

#[derive(Clone)]
pub(crate) struct Ui {
    pub workspace: Rc<RefCell<Workspace>>,
    pub revision: Signal<u64>,
    pub sidebar_visible: Signal<bool>,
    pub browse: Signal<library::Browse>,
    pub registry_filter: Signal<registry::Filter>,
    pub presets_filter: Signal<presets::Filter>,
    pub skills_filter: Signal<skills::Filter>,
    pub inspector_tab: Signal<mcp_inspector::Tab>,
    pub inspector_query: Signal<String>,
    pub inspector_expanded: Signal<BTreeSet<String>>,
    pub theme_pref: Signal<ui::ThemePreference>,
    pub usage: Signal<usage::UsageSummary>,
    pub add_preset: ElementRef,
    pub preset_row: ElementRef,
    pub preset_menu_origin: Signal<Option<String>>,
    owner: Owner,
}

impl Ui {
    pub(crate) fn toggle_sidebar(&self) {
        let next = !self.sidebar_visible.get_untracked();
        self.sidebar_visible.set(next);
        let _ = Storage::set_item("sidebar_visible", if next { "true" } else { "false" });
    }

    pub(crate) fn select_theme_preset(&self, preset: ui::ThemePreset) {
        self.theme_pref.update(|pref| {
            pref.selection = ui::ThemeSelection::Preset(preset);
            pref.save();
            pref.apply_runtime();
        });
    }

    pub(crate) fn select_custom_theme(&self) {
        self.theme_pref.update(|pref| {
            if pref.custom.is_some() {
                pref.selection = ui::ThemeSelection::Custom;
                pref.save();
                pref.apply_runtime();
            }
        });
    }

    pub(crate) fn install_custom_theme(&self, custom: ui::CustomTheme) {
        self.theme_pref.update(|pref| {
            pref.custom = Some(custom);
            pref.selection = ui::ThemeSelection::Custom;
            pref.save();
            pref.apply_runtime();
        });
        self.edit(|w| w.message.clear());
    }

    pub(crate) fn select_appearance(&self, appearance: nsh_core::platform::Appearance) {
        self.theme_pref.update(|pref| {
            pref.appearance = appearance;
            pref.save();
            pref.apply_runtime();
        });
    }

    pub(crate) fn set_timeout(&self, delay: Duration, f: impl FnOnce() + 'static) {
        self.owner.run(|| {
            set_timeout(delay, f);
        });
    }

    /// Runs `work` on a background thread and polls for its result on the UI thread
    /// while `still_active` returns true, delivering the result to `on_done`.
    pub(crate) fn spawn_blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        still_active: impl Fn(&Workspace) -> bool + 'static,
        on_done: impl FnOnce(&mut Workspace, T) + 'static,
    ) {
        let slot: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));
        let worker_slot = Arc::clone(&slot);
        std::thread::spawn(move || {
            let value = work();
            if let Ok(mut guard) = worker_slot.lock() {
                *guard = Some(value);
            }
        });
        self.poll_slot(slot, still_active, on_done);
    }

    fn poll_slot<T: Send + 'static>(
        &self,
        slot: Arc<Mutex<Option<T>>>,
        still_active: impl Fn(&Workspace) -> bool + 'static,
        on_done: impl FnOnce(&mut Workspace, T) + 'static,
    ) {
        let ui = self.clone();
        self.set_timeout(Duration::from_millis(50), move || {
            let done = slot.lock().ok().and_then(|mut guard| guard.take());
            if let Some(value) = done {
                if still_active(&ui.workspace.borrow()) {
                    ui.edit(move |w| on_done(w, value));
                }
            } else if still_active(&ui.workspace.borrow()) {
                ui.poll_slot(slot, still_active, on_done);
            }
        });
    }

    pub(crate) fn ensure_health_polling(&self) {
        let should_start = {
            let mut state = self.workspace.borrow_mut();
            if state.health.is_busy() && !state.health_polling {
                state.health_polling = true;
                true
            } else {
                false
            }
        };
        if should_start {
            self.poll_health();
        }
    }

    fn poll_health(&self) {
        let ui = self.clone();
        self.set_timeout(Duration::from_millis(100), move || {
            let (changed, keep_polling) = {
                let mut state = ui.workspace.borrow_mut();
                let changed = state.health.drain();
                let busy = state.health.is_busy();
                if !busy {
                    state.health_polling = false;
                }
                (changed, busy)
            };
            if changed {
                ui.revision.update(|n| *n += 1);
            }
            if keep_polling {
                ui.poll_health();
            }
        });
    }

    pub(crate) fn ensure_usage_loaded(&self) {
        let scan = {
            let mut w = self.workspace.borrow_mut();
            let Some(gen_id) = w.usage_cache.begin_scan() else {
                return;
            };
            let roots = w.recent.clone();
            let reg = w.registry.registry().cloned();
            (gen_id, roots, reg)
        };
        let (gen_id, roots, reg) = scan;
        let usage_sig = self.usage;
        self.spawn_blocking(
            move || usage::scan_recent_usage(&roots, reg.as_ref()),
            move |_| true,
            move |w, summary| {
                if w.usage_cache.finish_scan(gen_id, summary.clone()) {
                    usage_sig.set(summary);
                }
            },
        );
    }

    pub(crate) fn edit(&self, f: impl FnOnce(&mut Workspace)) {
        let mut state = self.workspace.borrow_mut();
        let previous = state.project().map(|p| p.root().to_owned());
        f(&mut state);
        state.sync_view_health_checks();
        let switched = previous.as_deref() != state.project().map(|p| p.root());
        drop(state);
        if switched {
            self.browse.set(library::Browse::default());
        }
        self.revision.update(|n| *n += 1);
        self.ensure_health_polling();
        self.ensure_usage_loaded();
    }

    pub(crate) fn edit_registry_text<T>(
        &self,
        change: impl FnOnce(&mut registry::Editor) -> T,
    ) -> T {
        let mut workspace = self.workspace.borrow_mut();
        let result = change(&mut workspace.registry);
        workspace.registry_text_revision += 1;
        result
    }

    pub(crate) fn apply(&self, request: Request) {
        self.edit(|workspace| workspace.apply(request));
    }

    pub(crate) fn set_item_enabled(
        &self,
        kind: agent_env::ResourceKind,
        id: String,
        enabled: bool,
    ) {
        self.edit(|workspace| {
            if let Some(request) = workspace
                .project()
                .map(|p| p.item_request(kind, id, enabled))
            {
                workspace.apply(request);
            }
        });
    }

    pub(crate) fn repair_item(&self, kind: agent_env::ResourceKind, id: String) {
        self.edit(|workspace| {
            if let Some(request) = workspace.project().map(|p| p.repair_item_request(kind, id)) {
                workspace.apply(request);
            }
        });
    }
}

pub(crate) fn missing_kind(kind: agent_env::ResourceKind) -> &'static str {
    if kind == agent_env::ResourceKind::Preset {
        "presets"
    } else {
        "MCP servers"
    }
}

pub(crate) fn action(label: impl Into<String>, perform: impl Fn() + 'static) -> impl IntoElement {
    button()
        .app_class(PRESSABLE)
        .px_3()
        .py_1()
        .rounded_md()
        .bg(|| theme().secondary)
        .on_press(perform)
        .child(text(label.into()))
}

pub(crate) fn folder_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn choice(
    ui: &Ui,
    label: &str,
    tip: &'static str,
    enabled: bool,
    request: Request,
) -> impl IntoElement + use<> {
    let ui = ui.clone();
    checkbox()
        .checked(enabled)
        .accessibility_label(label.to_owned())
        .accessibility_description(tip)
        .app_class(PRESSABLE)
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .rounded_md()
        .px(px(6.0))
        .py_1()
        .tooltip(styled_tooltip(tip))
        .on_change(move |_: &bool| ui.apply(request.clone()))
        .child(selection_mark(enabled))
        .child(
            text(label.to_owned())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM),
        )
        .child(ui::info_hint(tip))
}

fn project_page(ui: &Ui, p: &Project, health: &HealthMonitor) -> impl IntoElement + use<> {
    let manifest = p.manifest();
    let refresh = ui.clone();
    let mut header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(project_mark())
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    text(folder_name(p.root()))
                        .truncate()
                        .text_size(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(paths::row("project path", p.root(), None)),
        );
    let refresh_label = if p.reload_required() {
        "Reload"
    } else {
        "Refresh"
    };
    header = header.child(
        button()
            .test_id("project-refresh")
            .app_class(PRESSABLE)
            .h(px(34.0))
            .px(px(12.0))
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(card_surface)
            .on_press(move || {
                refresh.edit(Workspace::refresh_active_project);
            })
            .child(ui::refresh_icon(13.0))
            .child(
                text(refresh_label)
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM),
            ),
    );
    let mut body = view()
        .px(px(28.0))
        .py_5()
        .gap(px(14.0))
        .child(ui::breadcrumb(ui, "Projects", folder_name(p.root())))
        .child(header);
    if p.reload_required() {
        for warning in &p.status().warnings {
            body = body.child(text(warning.clone()));
        }
        for blocker in &p.status().hard_blockers {
            body = body.child(text(blocker.to_string()));
        }
        return view().flex_1().child(body);
    }

    let rows = p.items();
    let presentation = presentation::ProjectPresentation::from_project(p, &rows, health);
    for warning in &p.status().warnings {
        if !presentation.represents_header_warning(warning) {
            body = body.child(text(warning.clone()));
        }
    }
    for blocker in &p.status().hard_blockers {
        let msg = blocker.to_string();
        if !presentation.represents_header_warning(&msg) {
            body = body.child(text(msg));
        }
    }

    let has_agents = !p.state().agents.is_empty();
    let mut agents = view().flex_row().flex_wrap().items_center().gap_2().child(
        text("Agents")
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().muted_foreground),
    );
    for agent in &p.state().agents {
        let key = &agent.key;
        let enabled = !agent.project_disabled;
        let change = if enabled {
            Request::disable_agents([key.clone()])
        } else {
            Request::enable_agents([key.clone()])
        };
        let workspace = ui.clone();
        agents = agents.child(agent_toggle(key, &agent.display_name, enabled, move |_| {
            workspace.apply(change.clone())
        }));
    }
    let mut git_controls = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(10.0))
        .flex_shrink_0();
    if has_agents {
        git_controls = git_controls.child(view().w(px(1.0)).h(px(22.0)).bg(divider));
    }
    git_controls = git_controls
        .child(
            text("Git")
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(choice(
            ui,
            "Git ignore skills",
            "Automatically add agent-env managed skill symlinks and config files to this project's .gitignore.",
            manifest.gitignore,
            Request::set_gitignore(!manifest.gitignore),
        ));
    let mut settings = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2()
        .rounded_lg()
        .border_1()
        .border_color(border)
        .bg(card_surface);
    if has_agents {
        settings = settings.child(agents);
    }
    settings = settings.child(git_controls);
    body = body.child(settings).child(library::panel(ui, p, health));

    view().flex_1().child(scroll().flex_1().child(body))
}

fn catalog_count_label(available: Option<usize>, singular: &str, plural_noun: &str) -> String {
    match available {
        Some(count) => ui::plural(count, singular, plural_noun),
        None => "Unavailable".to_owned(),
    }
}

fn empty_workspace(ui: &Ui, state: &Workspace) -> impl IntoElement + use<> {
    let open_ui = ui.clone();
    let skills_count = state.skills.catalog().map(|c| c.skills.len());
    let servers_count = state.registry.registry().map(|r| r.mcp_servers.len());
    let presets_count = state.registry.registry().map(|r| r.presets.len());

    let mut card = view()
        .test_id("empty-workspace")
        .w(px(540.0))
        .max_w(percentage(0.92))
        .p_6()
        .gap_4()
        .rounded_lg()
        .border_1()
        .border_color(border)
        .bg(card_surface)
        .child(
            view()
                .gap_1()
                .child(
                    text("Open a project to view its Resources.")
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text("Choose a project folder or jump directly to your shared libraries.")
                        .text_size(px(13.0))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(ui::primary_button("Open project…", false, move || {
                    let ui = open_ui.clone();
                    spawn(async move {
                        if let Ok(Some(paths)) =
                            pick_paths(OpenDialog::folders().button_label("Open Project")).await
                            && let Some(path) = paths.into_iter().next()
                        {
                            ui.edit(|w| w.request(Destination::Project(path)));
                        }
                    });
                })),
        );

    if !state.recent.is_empty() {
        let mut recents = view().gap_2().child(
            text("Recent projects")
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        );
        let mut chips = view().flex_row().flex_wrap().items_center().gap_2();
        for path in state.recent.iter().take(6) {
            let nav_ui = ui.clone();
            let target = path.clone();
            chips = chips.child(ui::secondary_button(folder_name(path), move || {
                nav_ui.edit(|w| w.request(Destination::Project(target.clone())));
            }));
        }
        recents = recents.child(chips);
        card = card.child(recents);
    }

    let skills_ui = ui.clone();
    let servers_ui = ui.clone();
    let presets_ui = ui.clone();
    let summary_row = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(ui::secondary_button(
            format!(
                "Skills · {}",
                catalog_count_label(skills_count, "skill", "skills")
            ),
            move || {
                skills_ui.edit(|w| w.request(Destination::Skills(skills::Page::Library)));
            },
        ))
        .child(ui::secondary_button(
            format!(
                "MCP Servers · {}",
                catalog_count_label(servers_count, "server", "servers")
            ),
            move || {
                servers_ui.edit(|w| w.request(Destination::Registry(registry::Page::Library)));
            },
        ))
        .child(ui::secondary_button(
            format!(
                "Presets · {}",
                catalog_count_label(presets_count, "preset", "presets")
            ),
            move || {
                presets_ui.edit(|w| w.request(Destination::Presets));
            },
        ));
    card = card.child(summary_row);

    view()
        .flex_1()
        .items_center()
        .justify_center()
        .p_6()
        .child(card)
}

fn workspace(ui: &Ui) -> impl IntoElement + use<> {
    let state = ui.workspace.borrow();
    let sidebar_visible = ui.sidebar_visible.get();
    let mut right = view().flex_1().min_w_0().bg(workspace_surface);
    if !state.message.is_empty() {
        right = right.child(
            text(state.project().map_or_else(
                || state.message.clone(),
                |project| project.display_message(&state.message),
            ))
            .p_3(),
        );
    }
    if let Some(session) = &state.mcp_inspector {
        right = right.child(mcp_inspector::page(ui, session));
    } else {
        match &state.route {
            ActiveRoute::Registry => {
                right = right.child(registry::page(ui, &state.registry, &state.health));
            }
            ActiveRoute::Presets => {
                right = right.child(presets::overview_page(
                    ui,
                    &state.registry,
                    state.skills.catalog(),
                    state.preset_import_notice.as_deref(),
                ));
            }
            ActiveRoute::Preset(id) => {
                right = right.child(presets::detail_page(ui, &state.registry, id));
            }
            ActiveRoute::Skills => {
                right = right.child(skills::page(ui, &state.skills, state.registry.registry()));
            }
            ActiveRoute::Project {
                project,
                detail: Some(detail),
            } => {
                right = right.child(inspector::page(ui, project, detail, &state.health));
            }
            ActiveRoute::Project {
                project,
                detail: None,
            } => {
                right = right.child(project_page(ui, project, &state.health));
            }
            ActiveRoute::Empty => {
                if !sidebar_visible {
                    let show_ui = ui.clone();
                    right = right.child(
                        view()
                            .flex_row()
                            .items_center()
                            .flex_shrink_0()
                            .px(px(28.0))
                            .pt_5()
                            .child(ui::sidebar_toggle_button(false, false, move || {
                                show_ui.toggle_sidebar();
                            })),
                    );
                }
                right = right.child(empty_workspace(ui, &state));
            }
        }
    }

    let key_ui = ui.clone();
    let mut root = view()
        .flex_row()
        .flex_1()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .on_key_down(move |event: &KeyEvent| {
            let shortcut = (event.modifiers.ctrl || event.modifiers.cmd)
                && !event.modifiers.alt
                && !event.modifiers.shift;
            if shortcut && !event.repeat && event.key.eq_ignore_ascii_case("b") {
                key_ui.toggle_sidebar();
            }
        });
    if sidebar_visible {
        root = root.child(sidebar::view(ui, &state));
    }
    root = root.child(right);

    // Mount modal dialogs above the entire window so the backdrop dims the sidebar too.
    if let Some(confirmation) = &state.prompt {
        root = root.child(dialogs::apply_prompt(ui, &state, confirmation));
    }
    if let Some(prompt) = &state.registry_prompt {
        root = root.child(dialogs::registry_prompt(ui, prompt));
    }
    if let Some(session) = &state.preset_import {
        root = root.child(presets::import_dialog(ui, &state, session));
    }
    root
}

/// Root window for the native desktop app.
#[component]
pub fn App() -> impl IntoElement + use<> {
    let saved_theme = ui::ThemePreference::load();
    saved_theme.apply_runtime();
    let ui = Ui {
        workspace: Rc::new(RefCell::new(Workspace {
            recent: Storage::get_item("recent_projects")
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default(),
            ..Workspace::default()
        })),
        revision: signal(0),
        sidebar_visible: signal(
            Storage::get_item("sidebar_visible")
                .as_deref()
                .map(|v| v != "false")
                .unwrap_or(true),
        ),
        browse: signal(library::Browse::default()),
        registry_filter: signal(registry::Filter::default()),
        presets_filter: signal(presets::Filter::default()),
        skills_filter: signal(skills::Filter::default()),
        inspector_tab: signal(mcp_inspector::Tab::default()),
        inspector_query: signal(String::new()),
        inspector_expanded: signal(BTreeSet::new()),
        theme_pref: signal(saved_theme),
        usage: signal(usage::UsageSummary::default()),
        add_preset: element_ref(),
        preset_row: element_ref(),
        preset_menu_origin: signal(None),
        owner: Owner::current(),
    };
    ui.ensure_usage_loaded();
    let quit_ui = ui.clone();
    on_quit_request(move || {
        cancel_quit_request();
        quit_ui.edit(|w| w.request(Destination::Quit));
    });
    let mut attributes = WindowAttributes::default();
    attributes.close_on_press = Some(false);
    window()
        .id("main")
        .title("agent-env")
        .default_size(size(px(960.), px(680.)))
        .attributes(attributes)
        .content(move || {
            let close_ui = ui.clone();
            current_window().on_close_press(move |_| {
                close_ui.edit(|w| w.request(Destination::Quit));
            });
            let ui = ui.clone();
            dynamic(move || {
                ui.revision.get();
                workspace(&ui)
            })
        })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use agent_env::mcp::health::{Availability, HealthMonitor, MonitorConfig, ProberFn};
    use agent_env::mcp::probe::ProbeOutcome;
    use agent_env::registry::Registry;

    use super::*;

    #[test]
    fn opening_an_uninitialized_folder_waits_for_approval_before_switching() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut workspace = Workspace {
            route: ActiveRoute::Skills,
            recent: vec![root.join("previous")],
            ..Workspace::default()
        };
        workspace.request(Destination::Project(root.clone()));
        assert!(
            matches!(&workspace.prompt, Some(ProjectPrompt::Initialize(path)) if path == &root)
        );
        assert!(workspace.is_skills());
        workspace.cancel();
        assert!(workspace.prompt.is_none());
        assert!(workspace.is_skills());
        assert_eq!(workspace.recent, [root.join("previous")]);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    }

    fn wait_health(health: &mut HealthMonitor) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while health.is_busy() {
            health.drain();
            if !health.is_busy() {
                break;
            }
            assert!(Instant::now() < deadline, "health monitor did not settle");
            std::thread::sleep(Duration::from_millis(10));
        }
        health.drain();
    }

    #[test]
    fn view_triggered_health_checks_match_active_route_scope() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let registry_path = temp.path().join("agent-env");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(agent_env::registry::mcps_dir(&registry_path)).unwrap();
        fs::write(
            agent_env::registry::server_path(&registry_path, "enabled_srv"),
            "version = 1\ntransport = \"stdio\"\ncommand = \"ok-cmd\"\n",
        )
        .unwrap();
        fs::write(
            agent_env::registry::server_path(&registry_path, "disabled_srv"),
            "version = 1\ntransport = \"stdio\"\ncommand = \"fail-cmd\"\n",
        )
        .unwrap();
        fs::write(
            root.join(".agent-env.toml"),
            "version = 1\n[mcps]\nenabled_srv = true\n",
        )
        .unwrap();

        let prober: ProberFn = Arc::new(|server, _| match &server.connection {
            agent_env::mcp::Connection::Stdio { command, .. } if command == "ok-cmd" => {
                ProbeOutcome::connected(Some(server.name), None, Some(1), Duration::from_millis(2))
            }
            _ => ProbeOutcome::failed("unreachable", Duration::from_millis(2)),
        });

        let catalog = Registry::default();
        let project = Project::with_registry(&root, catalog, registry_path.clone()).unwrap();
        assert_eq!(
            project
                .enabled_mcp_servers()
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            vec!["enabled_srv"]
        );

        let enabled_conn = project.registry().mcp_servers["enabled_srv"]
            .connection
            .clone();
        let disabled_conn = project.registry().mcp_servers["disabled_srv"]
            .connection
            .clone();

        let mut ws = Workspace {
            registry: registry::Editor::with_path(Ok(registry_path)),
            health: HealthMonitor::with_prober(
                MonitorConfig {
                    timeout: Duration::from_secs(2),
                    concurrency: 2,
                    ttl: Duration::from_secs(60),
                },
                prober,
            ),
            ..Workspace::default()
        };

        // Non-project / non-MCP-Library routes do not schedule checks.
        ws.route = ActiveRoute::Presets;
        assert!(!ws.sync_view_health_checks());
        ws.route = ActiveRoute::Skills;
        assert!(!ws.sync_view_health_checks());
        ws.route = ActiveRoute::Registry;
        ws.registry
            .open(registry::Page::Server("enabled_srv".into()));
        assert!(!ws.sync_view_health_checks());

        // Project route checks ONLY enabled servers.
        ws.route = ActiveRoute::Project {
            project: Box::new(project),
            detail: None,
        };
        assert!(ws.sync_view_health_checks());
        wait_health(&mut ws.health);
        assert_eq!(
            ws.health
                .get("enabled_srv", &enabled_conn)
                .map(|e| e.availability()),
            Some(Availability::Available)
        );
        assert!(ws.health.get("disabled_srv", &disabled_conn).is_none());

        // MCP Library route does not automatically probe servers on entry.
        ws.route = ActiveRoute::Registry;
        ws.registry.open(registry::Page::Library);
        assert!(!ws.sync_view_health_checks());
        assert_eq!(
            ws.health
                .get("enabled_srv", &enabled_conn)
                .map(|e| e.availability()),
            Some(Availability::Available)
        );
        assert!(ws.health.get("disabled_srv", &disabled_conn).is_none());
    }

    #[test]
    fn refresh_active_project_detects_disk_edits_and_handles_missing_manifest_without_writes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("proj");
        let skill_src = temp.path().join("skill-a");
        let reg_dir = temp.path().join("reg");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&skill_src).unwrap();
        std::fs::write(skill_src.join("SKILL.md"), "original").unwrap();

        let catalog = agent_env::registry::Registry {
            skills: agent_env::registry::Registry::index_skills([agent_env::skill::Skill {
                name: "skill-a".into(),
                path: skill_src,
                description: None,
                tags: vec![],
                source_type: None,
                source_ref: None,
            }]),
            ..agent_env::registry::Registry::default()
        };
        let mut project = Project::with_registry(&root, catalog, reg_dir).unwrap();
        let req = Request::batch([
            Request::disable_agents(["codex", "claude_code", "antigravity"]),
            project.item_request(agent_env::ResourceKind::Skill, "skill-a".into(), true),
        ]);
        let ApplyOutcome::Confirm(confirm) = project.apply(req).unwrap() else {
            panic!("expected init confirmation");
        };
        assert!(matches!(
            project.confirm(confirm).unwrap(),
            ApplyOutcome::Applied
        ));

        let mut ws = Workspace {
            route: ActiveRoute::Project {
                project: Box::new(project),
                detail: None,
            },
            ..Workspace::default()
        };

        // Edit deployed skill on disk; refresh detects modification without applying repair.
        let local_file = root.join(".agents/skills/skill-a/SKILL.md");
        std::fs::write(&local_file, "edited-on-disk").unwrap();
        ws.refresh_active_project();
        assert_eq!(
            std::fs::read_to_string(&local_file).unwrap(),
            "edited-on-disk"
        );
        assert!(ws.prompt.is_none());

        // Remove manifest; refresh routes through initialization open guard without creating it.
        std::fs::remove_file(Manifest::path_in(&root)).unwrap();
        ws.refresh_active_project();
        assert!(matches!(ws.prompt, Some(ProjectPrompt::Initialize(_))));
        assert!(!Manifest::path_in(&root).exists());
    }

    #[test]
    fn catalog_count_label_distinguishes_unavailable_from_empty() {
        assert_eq!(catalog_count_label(None, "skill", "skills"), "Unavailable");
        assert_eq!(catalog_count_label(Some(0), "skill", "skills"), "0 skills");
        assert_eq!(
            catalog_count_label(Some(1), "server", "servers"),
            "1 server"
        );
        assert_eq!(
            catalog_count_label(Some(3), "preset", "presets"),
            "3 presets"
        );
    }
}
