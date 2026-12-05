//! Native macOS project workspace.

mod project;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use agent_env::engine::MutationIntent;
use agent_env::mcp::commands::SelectionChange;
use nsh_base::{button, checkbox, theme};
use nsh_core::desktop::WindowAttributes;
use nsh_core::element::desktop::{current_window, window};
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use project::Project;

#[native_module("agent-env/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[derive(Clone)]
enum Destination {
    Project(PathBuf),
    Close,
}

#[derive(Default)]
struct Workspace {
    recent: Vec<PathBuf>,
    project: Option<Project>,
    switching_to: Option<Destination>,
    message: String,
}

impl Workspace {
    fn request_open(&mut self, path: PathBuf) {
        if self.project.as_ref().is_some_and(Project::dirty) {
            self.switching_to = Some(Destination::Project(path));
        } else {
            self.open(path);
        }
    }

    fn open(&mut self, path: PathBuf) {
        self.switching_to = None;
        match Project::open(&path) {
            Ok(project) => {
                self.recent.retain(|p| p != &project.root && p != &path);
                self.recent.insert(0, project.root.clone());
                self.project = Some(project);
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
}

impl Ui {
    fn edit(&self, f: impl FnOnce(&mut Workspace)) {
        f(&mut self.workspace.borrow_mut());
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
                                    ui.edit(|w| w.request_open(path));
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
                .accessibility_label(path.display().to_string())
                .on_press({
                    let path = path.clone();
                    move || ui.edit(|w| w.request_open(path.clone()))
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
        body = body.child(choice(
            ui,
            &a.info.display_name,
            !a.project_disabled,
            saved.agents.disabled.contains(key) != a.project_disabled,
            change,
        ));
    }
    body = body
        .child(choice(
            ui,
            "Manage .gitignore",
            manifest.gitignore,
            saved.gitignore != manifest.gitignore,
            MutationIntent::SetGitignore {
                enabled: !manifest.gitignore,
            },
        ))
        .child(text("Library").text_size(px(20.)));
    for preset in &p.catalog.presets {
        let name = &preset.name;
        let checked = manifest.presets.enabled.contains(name);
        let names = vec![name.clone()];
        let change = if checked {
            MutationIntent::DisablePresets(names)
        } else {
            MutationIntent::EnablePresets(names)
        };
        body = body.child(choice(
            ui,
            &format!("{name} · Skill preset"),
            checked,
            saved.presets.enabled.contains(name) != checked,
            change,
        ));
    }
    for name in plan.target_state.skills.keys() {
        let checked = plan.target_state.effective_enabled.contains(name);
        let names = vec![name.clone()];
        let change = if checked {
            MutationIntent::DisableSkills(names)
        } else {
            MutationIntent::EnableSkills(names)
        };
        body = body.child(choice(
            ui,
            name,
            checked,
            plan.initial_state.effective_enabled.contains(name) != checked,
            change,
        ));
    }
    for id in p.registry.presets.keys() {
        let checked = manifest.mcp.presets.enabled.contains(id);
        let change = if checked {
            SelectionChange::DisablePreset(id.clone())
        } else {
            SelectionChange::EnablePreset(id.clone())
        };
        body = body.child(choice(
            ui,
            &format!("{id} · MCP preset"),
            checked,
            saved.mcp.presets.enabled.contains(id) != checked,
            p.mcp_edit(change),
        ));
    }
    let enabled = p.enabled_servers(false);
    let before = p.enabled_servers(true);
    for id in p.registry.servers.keys() {
        let checked = enabled.contains(id);
        let change = if checked {
            SelectionChange::DisableServer(id.clone())
        } else {
            SelectionChange::EnableServer(id.clone())
        };
        let pending = before.contains(id) != checked
            || saved.mcp.servers.enabled.contains(id) != manifest.mcp.servers.enabled.contains(id)
            || saved.mcp.servers.disabled.contains(id)
                != manifest.mcp.servers.disabled.contains(id);
        body = body.child(choice(ui, id, checked, pending, p.mcp_edit(change)));
    }
    let sync = ui.clone();
    let save = ui.clone();
    view().flex_1().child(scroll().flex_1().child(body)).child(
        view()
            .flex_row()
            .items_center()
            .justify_end()
            .gap_2()
            .p_3()
            .child(text(if p.dirty() { "Pending" } else { "" }))
            .child(action("Sync", move || {
                sync.stage(MutationIntent::Sync { update: false })
            }))
            .child(action("Save", move || {
                save.edit(|w| {
                    if let Some(p) = &mut w.project {
                        w.message = p.save().err().unwrap_or_default();
                    }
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
    if let Some(destination) = &state.switching_to {
        let title = match destination {
            Destination::Project(path) => {
                format!("Save changes before opening {}?", folder_name(path))
            }
            Destination::Close => "Save changes before closing?".into(),
        };
        let mut prompt = view().p_3().gap_2().child(text(title));
        for label in ["Save", "Discard", "Cancel"] {
            let ui = ui.clone();
            let destination = destination.clone();
            prompt = prompt.child(action(label, move || {
                ui.edit(|w| {
                    if label == "Cancel" {
                        w.switching_to = None;
                        return;
                    }
                    if label == "Save"
                        && let Some(p) = &mut w.project
                        && let Err(e) = p.save()
                    {
                        w.message = e;
                        return;
                    }
                    match &destination {
                        Destination::Project(path) => w.open(path.clone()),
                        Destination::Close => current_window().close(),
                    }
                });
            }));
        }
        right = right.child(prompt);
    } else if let Some(project) = &state.project {
        right = right.child(project_page(ui, project));
    } else {
        right = right
            .items_center()
            .justify_center()
            .child(text("Open a project to view its Library."));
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
    };
    let mut attributes = WindowAttributes::default();
    attributes.close_on_press = Some(false);
    window()
        .id("main")
        .title("agent-env")
        .default_size(size(px(960.), px(680.)))
        .attributes(attributes)
        .content(move || {
            let close_ui = ui.clone();
            let handle = current_window();
            handle.clone().on_close_press(move |_| {
                if close_ui
                    .workspace
                    .borrow()
                    .project
                    .as_ref()
                    .is_some_and(Project::dirty)
                {
                    close_ui.edit(|w| w.switching_to = Some(Destination::Close));
                } else {
                    handle.close();
                }
            });
            let ui = ui.clone();
            dynamic(move || {
                ui.revision.get();
                workspace(&ui)
            })
        })
}
