//! Native desktop project workspace.

mod inspector;
mod library;
use inspector::Detail;
mod project;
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
    SIDEBAR_INDICATOR, SIDEBAR_SECONDARY, SIDEBAR_SURFACE, WORKSPACE_BORDER, WORKSPACE_SURFACE,
    agent_toggle, project_mark, remove_project_button, selection_mark,
};

#[native_module("agent-env/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[derive(Clone)]
enum Destination {
    Project(PathBuf),
    Close,
    Quit,
}

#[derive(Default)]
struct Workspace {
    recent: Vec<PathBuf>,
    project: Option<Project>,
    prompt: Option<Confirmation>,
    message: String,
    detail: Option<Detail>,
}

impl Workspace {
    fn request(&mut self, destination: Destination) {
        if self.prompt.is_some() {
            return;
        }
        self.navigate(destination);
    }

    fn navigate(&mut self, destination: Destination) {
        match destination {
            Destination::Project(path) => self.open(path),
            Destination::Close | Destination::Quit => quit(),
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
                self.detail = None;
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
    browse: Signal<library::Browse>,
}

impl Ui {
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
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            text("Projects")
                .text_sm()
                .text_color(SIDEBAR_SECONDARY)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            button()
                .app_class(PRESSABLE)
                .bg(SIDEBAR_HOVER)
                .hover(|s| s.bg(SELECTED_PROJECT))
                .text_color(SIDEBAR_FOREGROUND)
                .rounded_md()
                .px_2()
                .py_1()
                .accessibility_label("Open Project…")
                .on_press(move || {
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
                })
                .child(text("+")),
        );
    let side = view()
        .w(px(205.))
        .p_4()
        .gap_3()
        .bg(SIDEBAR_SURFACE)
        .text_color(SIDEBAR_FOREGROUND)
        .child(header);
    let mut recent = view().gap_1();
    for path in &state.recent {
        let active = state.project.as_ref().is_some_and(|p| &p.root == path);
        recent = recent.child(recent_project_row(ui, path, active));
    }
    side.child(scroll().flex_1().child(recent))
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
                .app_class("active:opacity-80 focus-visible:outline-2 focus-visible:outline-ring")
                .selected(active)
                .flex_1()
                .min_w_0()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py_2()
                .rounded_md()
                .text_color(SIDEBAR_FOREGROUND)
                .test_id(&format!("recent-{}", path.display()))
                .accessibility_label(path.display().to_string())
                .accessibility_description("Press Delete to remove from Projects.")
                .on_press(move || {
                    open_ui.edit(|w| w.request(Destination::Project(open_path.clone())))
                })
                .child(view().w_1().h_4().rounded_sm().bg(if active {
                    SIDEBAR_INDICATOR
                } else {
                    AdaptiveColor::TRANSPARENT
                }))
                .child(
                    text(name.clone())
                        .flex_1()
                        .truncate()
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
    enabled: bool,
    pending: bool,
    intent: MutationIntent,
) -> impl IntoElement + use<> {
    let ui = ui.clone();
    let mut row = checkbox()
        .checked(enabled)
        .accessibility_label(label.to_owned())
        .app_class(PRESSABLE)
        .flex_row()
        .items_center()
        .gap_2()
        .rounded_md()
        .px_2()
        .py_1()
        .on_change(move |_: &bool| ui.apply(intent.clone()))
        .child(selection_mark(enabled))
        .child(text(label.to_owned()).text_sm());
    if pending {
        row = row.child(text("Pending").text_sm().text_color(PENDING_FOREGROUND));
    }
    row
}

fn project_page(ui: &Ui, p: &Project) -> impl IntoElement + use<> {
    let plan = &p.plan;
    let manifest = &plan.target_manifest;
    let saved = &plan.initial_manifest;
    let refresh = ui.clone();
    let header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(project_mark())
        .child(
            view()
                .flex_1()
                .gap_1()
                .child(
                    text(folder_name(&p.root))
                        .truncate()
                        .text_3xl()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(p.root.display().to_string())
                        .text_sm()
                        .truncate()
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(action(
            if p.reload_required {
                "Reload"
            } else {
                "Refresh"
            },
            move || {
                refresh.edit(|w| {
                    if let Some(p) = &mut w.project {
                        w.message = p.refresh().err().unwrap_or_default();
                    }
                })
            },
        ));
    let mut body = view().p_5().gap_4().child(header);
    for warning in &p.plan.warnings {
        body = body.child(text(warning.clone()));
    }
    for blocker in &p.plan.hard_blockers {
        body = body.child(text(blocker.to_string()));
    }
    if p.reload_required {
        return view().flex_1().child(body);
    }
    let mut settings = view()
        .gap_1()
        .border_b_1()
        .border_color(WORKSPACE_BORDER)
        .pb_3();
    let mut agents = view().flex_row().flex_wrap().items_center().gap_2();
    if !plan.target_state.agents.is_empty() {
        agents = agents.child(
            text("Target agents")
                .text_sm()
                .text_color(|| theme().muted_foreground),
        );
    }
    for agent in &plan.target_state.agents {
        let key = &agent.info.key;
        let enabled = !agent.project_disabled;
        let change = if enabled {
            MutationIntent::DisableAgents(vec![key.clone()])
        } else {
            MutationIntent::EnableAgents(vec![key.clone()])
        };
        let workspace = ui.clone();
        agents = agents.child(agent_toggle(&agent.info, enabled, move |_| {
            workspace.apply(change.clone())
        }));
    }
    if !plan.target_state.agents.is_empty() {
        settings = settings.child(agents);
    }
    let git = ui.clone();
    settings = settings.child(
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(choice(
                ui,
                "Manage .gitignore",
                manifest.gitignore,
                saved.gitignore != manifest.gitignore,
                MutationIntent::SetGitignore {
                    enabled: !manifest.gitignore,
                },
            ))
            .child(action("Git tracking", move || {
                git.edit(|w| w.detail = Some(Detail::Git))
            })),
    );
    body = body.child(settings).child(library::panel(ui, p));

    view().flex_1().child(scroll().flex_1().child(body))
}

fn workspace(ui: &Ui) -> impl IntoElement + use<> {
    let state = ui.workspace.borrow();
    let mut right = view().flex_1().bg(WORKSPACE_SURFACE);
    if !state.message.is_empty() {
        right = right.child(text(state.message.clone()).p_3());
    }
    if let Some(project) = &state.project {
        if let Some(detail) = &state.detail {
            right = right.child(inspector::page(ui, project, detail));
        } else {
            right = right.child(project_page(ui, project));
        }
    } else {
        right = right
            .items_center()
            .justify_center()
            .child(text("Open a project to view its Library."));
    }
    if let Some(confirmation) = &state.prompt {
        let title = "Apply over local changes?";
        let mut panel = view()
            .test_id("apply-prompt")
            .p_5()
            .gap_2()
            .child(text(title).font_weight(FontWeight::SEMIBOLD));
        for blocker in &confirmation.blockers {
            panel = panel.child(text(blocker.to_string()));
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

    view()
        .flex_row()
        .flex_1()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(sidebar(ui, &state))
        .child(right)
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
        browse: signal(library::Browse::default()),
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
