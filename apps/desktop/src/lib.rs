//! Native macOS project workspace.

mod inspector;
mod library;
use inspector::Detail;
mod project;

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

enum Prompt {
    Leave(Destination),
    EditLoss {
        confirmation: Confirmation,
        destination: Option<Destination>,
    },
}

#[derive(Default)]
struct Workspace {
    recent: Vec<PathBuf>,
    project: Option<Project>,
    prompt: Option<Prompt>,
    message: String,
    detail: Option<Detail>,
}

impl Workspace {
    fn request(&mut self, destination: Destination) {
        if self.prompt.is_some() {
            return;
        }
        if self.project.as_ref().is_some_and(Project::dirty) {
            self.prompt = Some(Prompt::Leave(destination));
        } else {
            self.navigate(destination);
        }
    }

    fn navigate(&mut self, destination: Destination) {
        match destination {
            Destination::Project(path) => self.open(path),
            Destination::Close => current_window().close(),
            Destination::Quit => quit(),
        }
    }

    fn save(&mut self, confirmation: Option<Confirmation>, destination: Option<Destination>) {
        let Some(project) = &mut self.project else {
            return;
        };
        self.message.clear();
        match project.save(confirmation) {
            Ok(SaveOutcome::Saved) => {
                if let Some(destination) = destination {
                    self.navigate(destination);
                }
            }
            Ok(SaveOutcome::Confirm(confirmation)) => {
                self.prompt = Some(Prompt::EditLoss {
                    confirmation,
                    destination,
                });
            }
            Err(error) => self.message = error,
        }
    }

    fn open(&mut self, path: PathBuf) {
        match Project::open(&path) {
            Ok(project) => {
                self.recent.retain(|p| p != &project.root && p != &path);
                self.recent.insert(0, project.root.clone());
                self.project = Some(project);
                self.detail = None;
                self.message = serde_json::to_string(&self.recent)
                    .map_err(|e| e.to_string())
                    .and_then(|json| {
                        Storage::set_item("recent_projects", json).map_err(|e| e.to_string())
                    })
                    .err()
                    .unwrap_or_default();
            }
            Err(e) => self.message = e,
        }
    }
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

    fn stage(&self, intent: MutationIntent) {
        self.edit(|w| {
            if let Some(p) = &mut w.project {
                w.message = p.stage(intent).err().unwrap_or_default();
            }
        });
    }
}

fn action(label: impl Into<String>, perform: impl Fn() + 'static) -> impl IntoElement {
    button()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(move || theme().secondary)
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
        .child(text("Recent Projects"))
        .child(
            button()
                .px_2()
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
    let mut side = view()
        .w(px(205.))
        .p_4()
        .gap_2()
        .bg(move || theme().muted)
        .child(header);
    for path in &state.recent {
        let ui = ui.clone();
        let path = path.clone();
        let active = state.project.as_ref().is_some_and(|p| p.root == path);
        side = side.child(
            button()
                .p_2()
                .rounded_md()
                .bg(move || {
                    if active {
                        theme().background
                    } else {
                        theme().muted
                    }
                })
                .test_id(&format!("recent-{}", path.display()))
                .accessibility_label(path.display().to_string())
                .on_press({
                    let path = path.clone();
                    move || ui.edit(|w| w.request(Destination::Project(path.clone())))
                })
                .child(text(folder_name(&path))),
        );
    }
    side
}

fn choice(
    ui: &Ui,
    label: &str,
    enabled: bool,
    pending: bool,
    intent: MutationIntent,
) -> impl IntoElement + use<> {
    let ui = ui.clone();
    let mark = if enabled { "☑" } else { "☐" };
    let mut row = checkbox()
        .checked(enabled)
        .accessibility_label(label.to_owned())
        .flex_row()
        .items_center()
        .p_2()
        .on_change(move |_: &bool| ui.stage(intent.clone()))
        .child(text(format!("{mark}   {label}")).flex_1());
    if pending {
        row = row.child(text("Pending").text_color(move || theme().muted_foreground));
    }
    row
}

fn project_page(ui: &Ui, p: &Project) -> impl IntoElement + use<> {
    let plan = &p.plan;
    let manifest = &plan.target_manifest;
    let saved = &plan.initial_manifest;
    let mut body = view()
        .p_5()
        .gap_2()
        .child(
            text(folder_name(&p.root))
                .text_size(px(24.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(text(p.root.display().to_string()).text_color(move || theme().muted_foreground));
    let refresh = ui.clone();
    body = body.child(action(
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
    for warning in &p.plan.warnings {
        body = body.child(text(warning.clone()));
    }
    for blocker in &p.plan.hard_blockers {
        body = body.child(text(blocker.to_string()));
    }
    if p.reload_required {
        return view().flex_1().child(body);
    }
    if !plan.target_state.agents.is_empty() {
        body = body.child(text("Target agents"));
    }
    for a in &plan.target_state.agents {
        let key = &a.info.key;
        let change = if a.project_disabled {
            MutationIntent::EnableAgents(vec![key.clone()])
        } else {
            MutationIntent::DisableAgents(vec![key.clone()])
        };
        let info = ui.clone();
        let agent_key = key.clone();
        body = body.child(
            view()
                .flex_row()
                .items_center()
                .child(choice(
                    ui,
                    &a.info.display_name,
                    !a.project_disabled,
                    saved.agents.disabled.contains(key) != a.project_disabled,
                    change,
                ))
                .child(
                    nsh_base::button()
                        .accessibility_label(format!("Details for {}", a.info.display_name))
                        .px_2()
                        .on_press(move || {
                            info.edit(|w| w.detail = Some(Detail::Agent(agent_key.clone())))
                        })
                        .child(text("Details")),
                ),
        );
    }
    let git = ui.clone();
    body = body
        .child(
            view()
                .flex_row()
                .items_center()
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
        )
        .child(text("Library").text_size(px(20.)));
    body = body.child(library::panel(ui, p));
    let mut footer = view().flex_row().items_center().justify_end().gap_2().p_3();
    if p.dirty() {
        let discard = ui.clone();
        footer = footer
            .child(text("Pending"))
            .child(action("Discard", move || {
                discard.edit(|w| {
                    if let Some(project) = &mut w.project {
                        project.discard();
                        w.message.clear();
                    }
                })
            }));
    }
    let sync = ui.clone();
    let save = ui.clone();
    view().flex_1().child(scroll().flex_1().child(body)).child(
        footer
            .child(action("Sync", move || {
                sync.stage(MutationIntent::Sync { update: false })
            }))
            .child(action("Save", move || {
                save.edit(|w| {
                    w.save(None, None);
                })
            })),
    )
}

fn workspace(ui: &Ui) -> impl IntoElement + use<> {
    let state = ui.workspace.borrow();
    let mut right = view().flex_1();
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
    if let Some(prompt) = &state.prompt {
        let (title, actions) = match prompt {
            Prompt::Leave(destination) => (
                match destination {
                    Destination::Project(path) => {
                        format!("Save changes before opening {}?", folder_name(path))
                    }
                    Destination::Close => "Save changes before closing?".into(),
                    Destination::Quit => "Save changes before quitting?".into(),
                },
                &["Save", "Discard", "Cancel"][..],
            ),
            Prompt::EditLoss { .. } => (
                "Save over local changes?".into(),
                &["Confirm save", "Cancel"][..],
            ),
        };
        let mut panel = view()
            .test_id("save-prompt")
            .p_5()
            .gap_2()
            .child(text(title.clone()).font_weight(FontWeight::SEMIBOLD));
        if let Prompt::EditLoss { confirmation, .. } = prompt {
            for blocker in &confirmation.blockers {
                panel = panel.child(text(blocker.to_string()));
            }
        }
        let mut buttons = view().flex_row().gap_2();
        for &label in actions {
            let ui = ui.clone();
            buttons = buttons.child(action(label, move || {
                ui.edit(|w| match (label, w.prompt.take()) {
                    ("Save", Some(Prompt::Leave(destination))) => w.save(None, Some(destination)),
                    ("Discard", Some(Prompt::Leave(destination))) => {
                        if let Some(project) = &mut w.project {
                            project.discard();
                        }
                        w.navigate(destination);
                    }
                    (
                        "Confirm save",
                        Some(Prompt::EditLoss {
                            confirmation,
                            destination,
                        }),
                    ) => w.save(Some(confirmation), destination),
                    _ => (),
                })
            }));
        }
        let cancel = ui.clone();
        right = right.child(
            nsh_base::dialog()
                .label(title)
                .on_cancel(move || cancel.edit(|w| w.prompt = None))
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
