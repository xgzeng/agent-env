//! Native desktop project workspace.

mod inspector;
mod library;
mod mcp_inspector;
use inspector::Detail;
mod project;
mod registry;
mod skills;
mod ui;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use agent_env::engine::MutationIntent;
use nsh_base::{button, checkbox, theme};
use nsh_core::desktop::WindowAttributes;
use nsh_core::element::desktop::{
    cancel_quit_request, current_window, on_quit_request, quit, window,
};
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use project::{Confirmation, Project, SaveOutcome};
use ui::{
    PENDING_FOREGROUND, PRESSABLE, SELECTED_PROJECT, SIDEBAR_FOREGROUND, SIDEBAR_HOVER,
    SIDEBAR_SECONDARY, SIDEBAR_SURFACE, WORKSPACE_BORDER, WORKSPACE_SURFACE, agent_toggle,
    project_mark, remove_project_button, selection_mark,
};

#[native_module("agent-env/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[derive(Clone)]
enum Destination {
    Project(PathBuf),
    Registry(registry::Page),
    Skills(skills::Page),
    AddPreset,
    Close,
    Quit,
}

enum RegistryPrompt {
    Discard(Destination),
    Delete(registry::Delete, String),
    Missing(agent_env::library::Kind, std::collections::BTreeSet<String>),
}

#[derive(Default)]
struct Workspace {
    recent: Vec<PathBuf>,
    project: Option<Project>,
    prompt: Option<Confirmation>,
    message: String,
    detail: Option<Detail>,
    mcp_inspector: Option<mcp_inspector::Session>,
    inspect_seq: u64,
    registry: registry::Editor,
    registry_active: bool,
    skills: skills::Viewer,
    skills_active: bool,
    registry_prompt: Option<RegistryPrompt>,
    registry_text_revision: u64,
}

impl Workspace {
    fn request(&mut self, destination: Destination) {
        if self.prompt.is_some() || self.registry_prompt.is_some() {
            return;
        }
        if self.registry_active {
            self.registry.commit_preset_fields();
        }
        if self.registry_active && self.registry.dirty() {
            self.registry_prompt = Some(RegistryPrompt::Discard(destination));
        } else {
            self.navigate(destination);
        }
    }

    fn navigate(&mut self, destination: Destination) {
        self.mcp_inspector = None;
        match destination {
            Destination::Project(path) => self.open(path),
            Destination::Registry(page) => {
                if !self.registry_active {
                    self.registry.reload();
                }
                self.project = None;
                self.detail = None;
                self.message.clear();
                self.skills_active = false;
                self.registry_active = true;
                self.registry.open(page);
            }
            Destination::Skills(page) => {
                if !self.skills_active || self.skills.catalog().is_none() {
                    self.skills.reload();
                }
                self.project = None;
                self.detail = None;
                self.message.clear();
                self.registry_active = false;
                self.skills_active = true;
                self.skills.open(page);
            }
            Destination::AddPreset => {
                if self.registry.add_preset() {
                    self.project = None;
                    self.detail = None;
                    self.message.clear();
                    self.skills_active = false;
                    self.registry_active = true;
                } else if self.project.is_none() {
                    self.skills_active = false;
                    self.registry_active = true;
                } else {
                    self.message = self
                        .registry
                        .error()
                        .unwrap_or("Could not add preset.")
                        .to_owned();
                }
            }
            Destination::Close | Destination::Quit => quit(),
        }
    }

    fn confirm_registry_delete(&mut self, item: registry::Delete) {
        if self.registry_prompt.is_none()
            && let Some(message) = self.registry.delete_message(&item)
        {
            self.registry_prompt = Some(RegistryPrompt::Delete(item, message));
        }
    }

    fn apply(&mut self, intent: MutationIntent) {
        if self.prompt.is_some() {
            return;
        }
        let Some(project) = &mut self.project else {
            return;
        };
        if let Err(error) = project.stage(intent) {
            self.message = error;
            return;
        }
        self.commit(None);
    }

    fn commit(&mut self, confirmation: Option<Confirmation>) {
        let Some(project) = &mut self.project else {
            return;
        };
        match project.save(confirmation) {
            Ok(SaveOutcome::Saved) => self.message.clear(),
            Ok(SaveOutcome::Confirm(confirmation)) => self.prompt = Some(confirmation),
            Err(error) => {
                project.discard();
                self.message = error;
            }
        }
    }

    fn cancel(&mut self) {
        self.prompt = None;
        if let Some(project) = &mut self.project {
            project.discard();
        }
    }

    fn open(&mut self, path: PathBuf) {
        match Project::open(&path) {
            Ok(project) => {
                let index = self
                    .recent
                    .iter()
                    .position(|p| p == &project.root || p == &path)
                    .unwrap_or(0);
                self.recent.retain(|p| p != &project.root && p != &path);
                self.recent.insert(index, project.root.clone());
                self.project = Some(project);
                self.registry_active = false;
                self.skills_active = false;
                self.registry.open(registry::Page::Library);
                self.detail = None;
                self.mcp_inspector = None;
                self.message = save_recent_projects(&self.recent).err().unwrap_or_default();
            }
            Err(e) => self.message = e,
        }
    }

    fn remove_recent(&mut self, path: &Path) {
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
        if self
            .project
            .as_ref()
            .is_some_and(|project| project.root == path)
        {
            self.project = None;
            self.detail = None;
        }
        self.message.clear();
    }
}

fn save_recent_projects(recent: &[PathBuf]) -> Result<(), String> {
    let json = serde_json::to_string(recent).map_err(|e| e.to_string())?;
    Storage::set_item("recent_projects", json).map_err(|e| e.to_string())
}

#[derive(Clone)]
struct Ui {
    workspace: Rc<RefCell<Workspace>>,
    revision: Signal<u64>,
    sidebar_visible: Signal<bool>,
    browse: Signal<library::Browse>,
    registry_filter: Signal<registry::Filter>,
    skills_filter: Signal<skills::Filter>,
    inspector_tab: Signal<mcp_inspector::Tab>,
    inspector_query: Signal<String>,
    inspector_expanded: Signal<std::collections::BTreeSet<String>>,
    add_preset: ElementRef,
    owner: Owner,
}

impl Ui {
    fn toggle_sidebar(&self) {
        let next = !self.sidebar_visible.get_untracked();
        self.sidebar_visible.set(next);
        let _ = Storage::set_item("sidebar_visible", if next { "true" } else { "false" });
    }
    fn set_timeout(&self, delay: std::time::Duration, f: impl FnOnce() + 'static) {
        self.owner.run(|| {
            set_timeout(delay, f);
        });
    }
    fn edit(&self, f: impl FnOnce(&mut Workspace)) {
        let mut state = self.workspace.borrow_mut();
        let previous = state.project.as_ref().map(|p| p.root.clone());
        f(&mut state);
        let switched = previous.as_ref() != state.project.as_ref().map(|p| &p.root);
        drop(state);
        if switched {
            self.browse.set(library::Browse::default());
        }
        self.revision.update(|n| *n += 1);
    }

    fn edit_registry_text<T>(&self, change: impl FnOnce(&mut registry::Editor) -> T) -> T {
        let mut workspace = self.workspace.borrow_mut();
        let result = change(&mut workspace.registry);
        workspace.registry_text_revision += 1;
        result
    }

    fn apply(&self, intent: MutationIntent) {
        self.edit(|workspace| workspace.apply(intent));
    }

    fn set_item_enabled(&self, kind: agent_env::library::Kind, id: String, enabled: bool) {
        self.edit(|workspace| {
            if let Some(project) = &workspace.project {
                workspace.apply(project.item_intent(kind, id, enabled));
            }
        });
    }
}

fn missing_kind(kind: agent_env::library::Kind) -> &'static str {
    if kind == agent_env::library::Kind::McpPreset {
        "MCP presets"
    } else {
        "MCP servers"
    }
}

fn action(label: impl Into<String>, perform: impl Fn() + 'static) -> impl IntoElement {
    button()
        .app_class(PRESSABLE)
        .px_3()
        .py_1()
        .rounded_md()
        .bg(|| theme().secondary)
        .on_press(perform)
        .child(text(label.into()))
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn sidebar(ui: &Ui, state: &Workspace) -> impl IntoElement + use<> {
    let picker = ui.clone();
    let header = view()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .justify_between()
        .px_1()
        .child(ui::sidebar_section_title("Projects"))
        .child(ui::sidebar_add_button("Open Project…", None, move || {
            let ui = picker.clone();
            spawn(async move {
                match pick_paths(OpenDialog::folders().button_label("Open Project")).await {
                    Ok(Some(paths)) => {
                        if let Some(path) = paths.into_iter().next() {
                            ui.edit(|w| w.request(Destination::Project(path)));
                        }
                    }
                    Err(e) => ui.edit(|w| w.message = e),
                    Ok(None) => (),
                }
            });
        }));
    let side = view()
        .w(px(205.))
        .px_3()
        .py(px(14.))
        .gap_3()
        .bg(SIDEBAR_SURFACE)
        .text_color(SIDEBAR_FOREGROUND);
    let mut recent = view().gap(px(2.));
    for path in &state.recent {
        let active = state.project.as_ref().is_some_and(|p| &p.root == path);
        recent = recent.child(recent_project_row(ui, path, active));
    }
    let catalog = state.registry.registry();
    let skills_catalog = state.skills.catalog();
    let server_count = catalog.map(|catalog| catalog.servers.len());
    let skill_count = skills_catalog.map(|catalog| catalog.skills.len());
    let presets = registry::unified_presets(skills_catalog, catalog);
    let preset_height = px(34.0 * presets.len() as f32);
    let recent_height = px(34.0 * state.recent.len() as f32);

    let skills_active = state.skills_active
        && matches!(
            state.skills.page,
            skills::Page::Library
                | skills::Page::Skill {
                    origin: skills::Origin::Library,
                    ..
                }
        );
    let skills_row = sidebar_library_row(
        "Skills",
        "Skill Library",
        Some("sidebar-skill-library"),
        skills_active,
        skill_count,
        ("skill", "skills"),
        {
            let ui = ui.clone();
            move || ui.edit(|w| w.request(Destination::Skills(skills::Page::Library)))
        },
    );

    let mcp_active =
        state.registry_active && !matches!(state.registry.page, registry::Page::Preset(_));
    let mcp_row = sidebar_library_row(
        "MCP",
        "MCP Library",
        None,
        mcp_active,
        server_count,
        ("server", "servers"),
        {
            let ui = ui.clone();
            move || ui.edit(|w| w.request(Destination::Registry(registry::Page::Library)))
        },
    );

    let hide_ui = ui.clone();
    side.child(
        view()
            .gap(px(2.))
            .child(
                view()
                    .flex_row()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .min_h_6()
                    .px_1()
                    .mb_1()
                    .child(ui::sidebar_section_title("Library"))
                    .child(ui::sidebar_toggle_button(true, true, move || {
                        hide_ui.toggle_sidebar();
                    })),
            )
            .child(skills_row)
            .child(mcp_row),
    )
    .child(view().h(px(1.0)).bg(SIDEBAR_HOVER))
    .child(
        view()
            .flex_row()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .px_1()
            .child(ui::sidebar_section_title("Presets"))
            .child(ui::sidebar_add_button("Add preset", Some(ui.add_preset), {
                let ui = ui.clone();
                move || ui.edit(|w| w.request(Destination::AddPreset))
            })),
    )
    .child(
        scroll()
            .h(preset_height)
            .min_h_0()
            .flex_shrink(1.0)
            .child(registry::preset_list(
                ui,
                &presets,
                &state.registry,
                state.registry_active,
                &state.skills,
                state.skills_active,
                skills_catalog.is_some(),
            )),
    )
    .child(view().h(px(1.0)).bg(SIDEBAR_HOVER))
    .child(header)
    .child(
        scroll()
            .h(recent_height)
            .min_h_0()
            .flex_shrink(1.0)
            .child(recent),
    )
}

fn sidebar_library_row(
    title: &'static str,
    accessibility_label: &'static str,
    test_id: Option<&'static str>,
    active: bool,
    count: Option<usize>,
    nouns: (&'static str, &'static str),
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let mut row = button()
        .app_class(ui::SIDEBAR_PRESSABLE)
        .selected(active)
        .h_8()
        .hover(move |style| {
            style.bg(if active {
                SELECTED_PROJECT
            } else {
                SIDEBAR_HOVER
            })
        })
        .rounded_md()
        .pl(px(6.))
        .pr_2()
        .flex_row()
        .items_center()
        .gap_2()
        .text_color(SIDEBAR_FOREGROUND)
        .accessibility_label(accessibility_label)
        .bg(if active {
            SELECTED_PROJECT
        } else {
            SIDEBAR_SURFACE
        })
        .on_press(on_press)
        .child(ui::sidebar_indicator(active))
        .child(
            text(title)
                .flex_1()
                .truncate()
                .text_size(px(13.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                }),
        );
    if let Some(id) = test_id {
        row = row.test_id(id);
    }
    if let Some(count) = count {
        let noun = if count == 1 { nouns.0 } else { nouns.1 };
        row = row
            .accessibility_description(format!("{count} {noun}"))
            .child(
                text(count.to_string())
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(SIDEBAR_SECONDARY)
                    .text_right(),
            );
    }
    row
}

fn recent_project_row(ui: &Ui, path: &Path, active: bool) -> impl IntoElement + use<> {
    let open_ui = ui.clone();
    let open_path = path.to_owned();
    let remove_ui = ui.clone();
    let remove_path = path.to_owned();
    let remove = move || remove_ui.edit(|workspace| workspace.remove_recent(&remove_path));
    let remove_with_key = remove.clone();
    let name = folder_name(path);

    view()
        .group()
        .flex_row()
        .items_center()
        .h_8()
        .pr_1()
        .rounded_md()
        .bg(if active {
            SELECTED_PROJECT
        } else {
            SIDEBAR_SURFACE
        })
        .hover(move |s| {
            s.bg(if active {
                SELECTED_PROJECT
            } else {
                SIDEBAR_HOVER
            })
        })
        .on_key_down(move |event: &KeyEvent| {
            if event.key.as_str() == "Delete"
                && !event.repeat
                && event.modifiers == Default::default()
            {
                remove_with_key();
            }
        })
        .child(
            button()
                .app_class(ui::SIDEBAR_PRESSABLE)
                .selected(active)
                .flex_1()
                .min_w_0()
                .h_8()
                .flex_row()
                .items_center()
                .gap_2()
                .pl(px(6.))
                .pr_1()
                .rounded_md()
                .text_color(SIDEBAR_FOREGROUND)
                .test_id(&format!("recent-{}", path.display()))
                .accessibility_label(path.display().to_string())
                .accessibility_description("Press Delete to remove from Projects.")
                .on_press(move || {
                    open_ui.edit(|w| w.request(Destination::Project(open_path.clone())))
                })
                .child(ui::sidebar_indicator(active))
                .child(
                    text(name.clone())
                        .flex_1()
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        }),
                ),
        )
        .child(remove_project_button(name, remove))
}

fn choice(
    ui: &Ui,
    label: &str,
    tip: &'static str,
    enabled: bool,
    pending: bool,
    intent: MutationIntent,
) -> impl IntoElement + use<> {
    let ui = ui.clone();
    let mut row = checkbox()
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
        .tooltip(
            nsh_base::tooltip()
                .rounded_md()
                .bg(ui::LIBRARY_SURFACE)
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .px_2()
                .py_1()
                .child(text(tip).text_sm()),
        )
        .on_change(move |_: &bool| ui.apply(intent.clone()))
        .child(selection_mark(enabled))
        .child(
            text(label.to_owned())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM),
        );
    if pending {
        row = row.child(
            text("Pending")
                .text_size(px(11.5))
                .text_color(PENDING_FOREGROUND),
        );
    }
    row.child(ui::info_hint(tip))
}

fn project_page(ui: &Ui, p: &Project) -> impl IntoElement + use<> {
    let plan = &p.plan;
    let manifest = &plan.target_manifest;
    let saved = &plan.initial_manifest;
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
                    text(folder_name(&p.root))
                        .truncate()
                        .text_size(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(p.root.display().to_string())
                        .text_size(px(13.0))
                        .truncate()
                        .text_color(|| theme().muted_foreground),
                ),
        );
    if p.reload_required {
        header = header.child(
            button()
                .app_class(PRESSABLE)
                .h(px(34.0))
                .px(px(14.0))
                .items_center()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(WORKSPACE_BORDER)
                .bg(ui::LIBRARY_SURFACE)
                .on_press(move || {
                    refresh.edit(|w| {
                        if let Some(p) = &mut w.project {
                            w.message = p.refresh().err().unwrap_or_default();
                        }
                    })
                })
                .child(
                    text("Reload")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM),
                ),
        );
    }
    let mut body = view()
        .px(px(28.0))
        .py_5()
        .gap(px(14.0))
        .child(ui::breadcrumb(ui, "Projects", folder_name(&p.root)))
        .child(header);
    for warning in &p.plan.warnings {
        body = body.child(text(warning.clone()));
    }
    for blocker in &p.plan.hard_blockers {
        body = body.child(text(blocker.to_string()));
    }
    if p.reload_required {
        return view().flex_1().child(body);
    }
    let has_agents = !plan.target_state.agents.is_empty();
    let mut agents = view().flex_row().flex_wrap().items_center().gap_1();
    for agent in &plan.target_state.agents {
        let key = &agent.key;
        let enabled = !agent.project_disabled;
        let change = if enabled {
            MutationIntent::DisableAgents(vec![key.clone()])
        } else {
            MutationIntent::EnableAgents(vec![key.clone()])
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
        git_controls = git_controls.child(view().w(px(1.0)).h(px(22.0)).bg(ui::CARD_DIVIDER));
    }
    git_controls = git_controls.child(choice(
        ui,
        "Git ignore skills",
        "Automatically add agent-env managed skill symlinks and config files to this project's .gitignore.",
        manifest.gitignore,
        saved.gitignore != manifest.gitignore,
        MutationIntent::SetGitignore {
            enabled: !manifest.gitignore,
        },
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
        .border_color(WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE);
    if has_agents {
        settings = settings.child(agents);
    }
    settings = settings.child(git_controls);
    body = body.child(settings).child(library::panel(ui, p));

    view().flex_1().child(scroll().flex_1().child(body))
}

fn workspace(ui: &Ui) -> impl IntoElement + use<> {
    let state = ui.workspace.borrow();
    let sidebar_visible = ui.sidebar_visible.get();
    let mut right = view().flex_1().min_w_0().bg(WORKSPACE_SURFACE);
    if !state.message.is_empty() {
        right = right.child(
            text(state.project.as_ref().map_or_else(
                || state.message.clone(),
                |project| project.display_message(&state.message),
            ))
            .p_3(),
        );
    }
    if let Some(session) = &state.mcp_inspector {
        right = right.child(mcp_inspector::page(ui, session));
    } else if state.registry_active {
        right = right.child(registry::page(ui, &state.registry, state.skills.catalog()));
    } else if state.skills_active {
        right = right.child(skills::page(ui, &state.skills, state.registry.registry()));
    } else if let Some(project) = &state.project {
        if let Some(detail) = &state.detail {
            right = right.child(inspector::page(ui, project, detail));
        } else {
            right = right.child(project_page(ui, project));
        }
    } else {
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
        right = right.child(
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .child(text("Open a project to view its Library.")),
        );
    }
    if let Some(confirmation) = &state.prompt {
        let title = "Apply over local changes?";
        let mut panel = view()
            .test_id("apply-prompt")
            .p_5()
            .gap_2()
            .child(text(title).font_weight(FontWeight::SEMIBOLD));
        for blocker in &confirmation.blockers {
            let message = blocker.to_string();
            panel = panel.child(text(
                state
                    .project
                    .as_ref()
                    .map_or(message.clone(), |project| project.display_message(&message)),
            ));
        }
        let confirm = ui.clone();
        let discard = ui.clone();
        let buttons = view()
            .flex_row()
            .gap_2()
            .child(action("Apply", move || {
                confirm.edit(|w| {
                    if let Some(confirmation) = w.prompt.take() {
                        w.commit(Some(confirmation));
                    }
                })
            }))
            .child(action("Cancel", move || discard.edit(Workspace::cancel)));
        let cancel = ui.clone();
        right = right.child(
            nsh_base::dialog()
                .label(title)
                .on_cancel(move || cancel.edit(Workspace::cancel))
                .child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .bg(move || theme().foreground.opacity(0.25))
                        .child(
                            view()
                                .w(px(460.))
                                .max_h(px(400.))
                                .bg(move || theme().background)
                                .rounded_md()
                                .child(scroll().child(panel.child(buttons))),
                        ),
                ),
        );
    }

    if let Some(prompt) = &state.registry_prompt {
        let is_discard = matches!(prompt, RegistryPrompt::Discard(_));
        let (title, message, label) = match prompt {
            RegistryPrompt::Discard(_) => (
                "Unsaved changes",
                "Save your changes before leaving, or discard them?".to_owned(),
                "Discard",
            ),
            RegistryPrompt::Delete(_, message) => {
                ("Delete MCP definition?", message.clone(), "Delete")
            }
            RegistryPrompt::Missing(kind, ids) => (
                "Disable missing selections?",
                format!(
                    "Disable {} missing {} in this project?",
                    ids.len(),
                    missing_kind(*kind)
                ),
                "Disable selections",
            ),
        };
        let dismiss = ui.clone();
        let cancel = ui.clone();
        let confirm = ui.clone();
        let save_confirm = ui.clone();
        let add_preset = ui.add_preset;
        let mut actions = view()
            .flex_row()
            .justify_end()
            .gap_2()
            .child(action("Cancel", move || {
                cancel.edit(|w| w.registry_prompt = None)
            }))
            .child(action(label, move || {
                confirm.edit(|w| match w.registry_prompt.take() {
                    Some(RegistryPrompt::Discard(destination)) => w.navigate(destination),
                    Some(RegistryPrompt::Delete(item, _)) => {
                        if w.registry.delete(item) {
                            add_preset.focus();
                        }
                        if !w.registry_active {
                            w.message = w.registry.error().unwrap_or_default().to_owned();
                        }
                    }
                    Some(RegistryPrompt::Missing(kind, ids)) => {
                        if let Some(project) = &w.project {
                            w.apply(project.disable_missing(kind, ids));
                        }
                    }
                    None => (),
                })
            }));
        if is_discard {
            actions = actions.child(
                nsh_base::button()
                    .app_class(PRESSABLE)
                    .h(px(32.0))
                    .px(px(14.0))
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .bg(ui::SAVE_SURFACE)
                    .text_color(ui::SAVE_FOREGROUND)
                    .on_press(move || {
                        save_confirm.edit(|w| {
                            if let Some(RegistryPrompt::Discard(destination)) =
                                w.registry_prompt.take()
                                && w.registry.save_server()
                            {
                                w.navigate(destination);
                            }
                        })
                    })
                    .child(
                        text("Save")
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            );
        }
        right = right.child(
            nsh_base::dialog()
                .label(title)
                .on_cancel(move || dismiss.edit(|w| w.registry_prompt = None))
                .child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .bg(|| theme().foreground.opacity(0.25))
                        .child(
                            view()
                                .max_w(px(460.0))
                                .p_5()
                                .gap_3()
                                .rounded_md()
                                .bg(|| theme().background)
                                .child(text(title).font_weight(FontWeight::SEMIBOLD))
                                .child(text(message))
                                .child(actions),
                        ),
                ),
        );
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
        root = root.child(sidebar(ui, &state));
    }
    root.child(right)
}

/// Root window for the native desktop app.
#[component]
pub fn App() -> impl IntoElement + use<> {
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
        skills_filter: signal(skills::Filter::default()),
        inspector_tab: signal(mcp_inspector::Tab::default()),
        inspector_query: signal(String::new()),
        inspector_expanded: signal(std::collections::BTreeSet::new()),
        add_preset: element_ref(),
        owner: Owner::current(),
    };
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
                close_ui.edit(|w| w.request(Destination::Close));
            });
            let ui = ui.clone();
            dynamic(move || {
                ui.revision.get();
                workspace(&ui)
            })
        })
}
