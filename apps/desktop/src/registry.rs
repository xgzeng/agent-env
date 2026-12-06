//! Per-user MCP Library workspace and definition forms.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agent_env::mcp::commands;
use agent_env::mcp::registry::{
    Connection, Registry, Server,
    editor::{Edit, Error, Snapshot},
};
use nsh_base::theme;
use nsh_core::prelude::*;

use super::{Destination, Ui, action, ui};

#[derive(Clone)]
pub(super) enum Page {
    Library,
    Server(String),
    Preset(String),
}

#[derive(Clone)]
pub(super) enum Delete {
    Server(String),
    Preset(String),
}

pub(super) struct Editor {
    pub path: Result<PathBuf, String>,
    pub page: Page,
    snapshot: Option<Snapshot>,
    error: Option<String>,
    stale: bool,
    draft: Option<ServerForm>,
    preset_draft: Option<PresetForm>,
    member_error: Option<(String, String)>,
}

#[derive(Clone, PartialEq)]
struct PresetForm {
    name: String,
    description: String,
}

impl From<&agent_env::mcp::registry::Preset> for PresetForm {
    fn from(preset: &agent_env::mcp::registry::Preset) -> Self {
        Self {
            name: preset.name.clone().unwrap_or_default(),
            description: preset.description.clone().unwrap_or_default(),
        }
    }
}

#[derive(Clone, Default, PartialEq)]
struct ServerForm {
    name: String,
    description: String,
    http: bool,
    command: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    endpoint: String,
    bearer: String,
    headers: Vec<(String, String)>,
}

impl From<&Server> for ServerForm {
    fn from(server: &Server) -> Self {
        let mut form = Self {
            name: server.name.clone().unwrap_or_default(),
            description: server.description.clone().unwrap_or_default(),
            ..Self::default()
        };
        match &server.connection {
            Connection::Stdio { command, args, env } => {
                form.command.clone_from(command);
                form.args.clone_from(args);
                form.env = env.iter().map(|(a, b)| (a.clone(), b.clone())).collect();
            }
            Connection::Http {
                url,
                bearer_token_env_var,
                header_env,
            } => {
                form.http = true;
                form.endpoint.clone_from(url);
                form.bearer = bearer_token_env_var.clone().unwrap_or_default();
                form.headers = header_env
                    .iter()
                    .map(|(a, b)| (a.clone(), b.clone()))
                    .collect();
            }
        }
        form
    }
}

fn optional(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_owned())
}

fn mappings(rows: &[(String, String)]) -> Result<BTreeMap<String, String>, String> {
    let mut result = BTreeMap::new();
    for (name, value) in rows {
        if name.trim().is_empty() && value.trim().is_empty() {
            continue;
        }
        if result
            .insert(name.trim().to_owned(), value.trim().to_owned())
            .is_some()
        {
            return Err("Each mapping must have a unique destination.".into());
        }
    }
    Ok(result)
}

impl ServerForm {
    fn server(&self) -> Result<Server, String> {
        let connection = if self.http {
            Connection::Http {
                url: self.endpoint.trim().into(),
                bearer_token_env_var: optional(self.bearer.trim()),
                header_env: mappings(&self.headers)?,
            }
        } else {
            Connection::Stdio {
                command: self.command.clone(),
                args: self.args.clone(),
                env: mappings(&self.env)?,
            }
        };
        Ok(Server {
            name: optional(self.name.trim()),
            description: optional(&self.description),
            connection,
        })
    }
}

impl Default for Editor {
    fn default() -> Self {
        Self::with_path(commands::registry_path().map_err(|e| e.to_string()))
    }
}

impl Editor {
    pub fn with_path(path: Result<PathBuf, String>) -> Self {
        let mut editor = Self {
            path,
            page: Page::Library,
            snapshot: None,
            error: None,
            stale: false,
            draft: None,
            preset_draft: None,
            member_error: None,
        };
        editor.reload();
        editor
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn reload(&mut self) {
        let had_error = self.stale;
        match self
            .path
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|path| Snapshot::read(path).map_err(|e| e.to_string()))
        {
            Ok(snapshot) => {
                let removed = match &self.page {
                    Page::Server(id) => !snapshot.registry().servers.contains_key(id),
                    Page::Preset(id) => !snapshot.registry().presets.contains_key(id),
                    _ => false,
                };
                self.snapshot = Some(snapshot);
                self.member_error = None;
                self.error = if removed {
                    Some(
                        "This definition was removed on disk. Your draft is still available."
                            .into(),
                    )
                } else {
                    had_error
                        .then(|| "Registry reloaded. Review your changes before saving.".into())
                };
                self.stale = false;
            }
            Err(error) => {
                self.snapshot = None;
                self.error = Some(error);
            }
        }
    }

    pub fn registry(&self) -> Option<&Registry> {
        self.snapshot.as_ref().map(Snapshot::registry)
    }

    pub fn dirty(&self) -> bool {
        if let (Page::Preset(id), Some(draft)) = (&self.page, &self.preset_draft) {
            return self
                .registry()
                .and_then(|registry| registry.presets.get(id))
                .is_none_or(|preset| *draft != PresetForm::from(preset));
        }
        self.draft.as_ref().is_some_and(|draft| match &self.page {
            Page::Server(id) => self
                .registry()
                .and_then(|registry| registry.servers.get(id))
                .is_none_or(|server| draft.server().as_ref() != Ok(server)),
            _ => *draft != ServerForm::default(),
        })
    }

    pub fn open(&mut self, page: Page) {
        self.preset_draft = match &page {
            Page::Preset(id) => self
                .registry()
                .and_then(|registry| registry.presets.get(id))
                .map(PresetForm::from),
            _ => None,
        };
        self.member_error = None;
        self.draft = match &page {
            Page::Library | Page::Preset(_) => None,
            Page::Server(id) => self
                .registry()
                .and_then(|registry| registry.servers.get(id))
                .map(ServerForm::from),
        };
        self.page = page;
        if self.snapshot.is_some() && !self.stale {
            self.error = None;
        }
    }

    fn save(&mut self, edit: Edit<'_>) -> Result<Option<String>, String> {
        if self.stale {
            return Err("Reload the MCP registry before editing.".into());
        }
        let Some(snapshot) = &self.snapshot else {
            return Err("MCP registry is unavailable.".into());
        };
        match snapshot.save(edit) {
            Ok((snapshot, created)) => {
                self.snapshot = Some(snapshot);
                Ok(created)
            }
            Err(error) => {
                self.stale = matches!(error, Error::Stale);
                Err(error.to_string())
            }
        }
    }

    /// Persist the active form once it contains a valid edit.
    pub fn commit_fields(&mut self) {
        if self.stale || !self.dirty() {
            return;
        }
        match self.page {
            Page::Server(_) => self.save_server(),
            Page::Preset(_) => self.save_preset(),
            Page::Library => (),
        }
    }

    fn save_server(&mut self) {
        let (Page::Server(id), Some(form)) = (&self.page, &self.draft) else {
            return;
        };
        let id = id.clone();
        match form.server() {
            Ok(server) => match self.save(Edit::Server(Some(&id), server)) {
                Ok(_) => self.error = None,
                Err(error) => self.error = Some(error),
            },
            Err(error) => self.error = Some(error),
        }
    }

    pub fn add_server(&mut self) {
        match self.save(Edit::AddServer) {
            Ok(Some(id)) => self.open(Page::Server(id)),
            Ok(None) => (),
            Err(error) => self.error = Some(error),
        }
    }

    pub fn add_preset(&mut self) -> bool {
        match self.save(Edit::AddPreset) {
            Ok(Some(id)) => {
                self.open(Page::Preset(id));
                true
            }
            Ok(None) => false,
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }

    fn save_preset(&mut self) {
        let (Page::Preset(id), Some(form)) = (&self.page, &self.preset_draft) else {
            return;
        };
        let id = id.clone();
        match self.save(Edit::PresetDetails {
            id: &id,
            name: form.name.clone(),
            description: optional(&form.description),
        }) {
            Ok(_) => {
                self.preset_draft = self
                    .registry()
                    .and_then(|registry| registry.presets.get(&id))
                    .map(PresetForm::from);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn set_member(&mut self, preset: &str, server: &str, enabled: bool) {
        self.member_error = self
            .save(Edit::Member {
                preset,
                server,
                enabled,
            })
            .err()
            .map(|message| (server.to_owned(), message));
    }

    pub fn delete_message(&self, item: &Delete) -> Option<String> {
        let registry = self.registry()?;
        let name = match item {
            Delete::Server(id) => {
                label(registry.servers.get(id)?.name.as_deref(), "Unnamed server")
            }
            Delete::Preset(id) => {
                label(registry.presets.get(id)?.name.as_deref(), "Unnamed preset")
            }
        };
        let discards = match (item, &self.page) {
            (Delete::Server(a), Page::Server(b)) | (Delete::Preset(a), Page::Preset(b)) => {
                a == b && self.dirty()
            }
            _ => false,
        };
        let draft = if discards {
            " Unsaved edits will be discarded."
        } else {
            ""
        };
        Some(format!(
            "Delete {name}? Projects may still reference it, and previously deployed servers may stay active after sync. Disable missing selections in affected projects to reconcile their deployments.{draft}"
        ))
    }

    pub fn delete(&mut self, item: Delete) -> bool {
        let (edit, selected) = match (&item, &self.page) {
            (Delete::Server(id), Page::Server(active)) => (Edit::DeleteServer(id), id == active),
            (Delete::Preset(id), Page::Preset(active)) => (Edit::DeletePreset(id), id == active),
            (Delete::Server(id), _) => (Edit::DeleteServer(id), false),
            (Delete::Preset(id), _) => (Edit::DeletePreset(id), false),
        };
        match self.save(edit) {
            Ok(_) => {
                self.error = None;
                if selected {
                    self.open(Page::Library);
                }
                selected && matches!(item, Delete::Preset(_))
            }
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }
}

fn label<'a>(name: Option<&'a str>, fallback: &'a str) -> &'a str {
    name.unwrap_or(fallback)
}

fn transport(connection: &Connection) -> &'static str {
    match connection {
        Connection::Stdio { .. } => "Stdio",
        Connection::Http { .. } => "Streamable HTTP",
    }
}

fn edit_form(ui: &Ui, f: impl Fn(&mut ServerForm) + 'static) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || {
        ui.edit(|workspace| {
            if let Some(form) = workspace.registry.draft.as_mut() {
                f(form);
                workspace.registry.commit_fields();
            }
        })
    }
}

fn update_field(
    ui: &Ui,
    f: impl Fn(&mut ServerForm, String) + Clone + 'static,
) -> impl Fn(&str) + Clone + 'static {
    let ui = ui.clone();
    move |value| {
        ui.edit_registry_text(|editor| {
            if let Some(form) = editor.draft.as_mut() {
                f(form, value.to_owned());
            }
        })
    }
}

fn commit_fields(ui: &Ui) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || apply_field_commit(&ui)
}

fn apply_field_commit(ui: &Ui) {
    let should_commit = {
        let workspace = ui.workspace.borrow();
        workspace.registry_prompt.is_none()
            && workspace.registry_active
            && workspace.registry.dirty()
    };
    if should_commit {
        ui.edit(|workspace| workspace.registry.commit_fields());
    }
}

fn blur_fields(ui: &Ui) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || {
        let ui = ui.clone();
        let revision = ui.revision.get_untracked();
        let text_revision = ui.workspace.borrow().registry_text_revision;
        // Finish click activation before a saved sidebar name can rebuild the pane.
        set_timeout(std::time::Duration::from_millis(160), move || {
            if ui.revision.get_untracked() == revision
                && ui.workspace.borrow().registry_text_revision == text_revision
            {
                apply_field_commit(&ui);
            }
        });
    }
}

fn server_field(
    ui: &Ui,
    label: impl Into<String>,
    value: String,
    update: impl Fn(&mut ServerForm, String) + Clone + 'static,
) -> impl IntoElement {
    ui::editor_field(
        label,
        value,
        update_field(ui, update),
        blur_fields(ui),
        commit_fields(ui),
    )
}

fn mapping_rows(ui: &Ui, items: &[(String, String)], http: bool) -> impl IntoElement + use<> {
    let mut rows = view()
        .gap_2()
        .child(text(if http { "Headers" } else { "Environment" }));
    for (index, (destination, origin)) in items.iter().enumerate() {
        rows = rows.child(
            view()
                .flex_row()
                .items_end()
                .gap_2()
                .child(server_field(
                    ui,
                    format!(
                        "{} {}",
                        if http { "Header" } else { "Child variable" },
                        index + 1
                    ),
                    destination.clone(),
                    move |form, value| {
                        if http {
                            form.headers[index].0 = value;
                        } else {
                            form.env[index].0 = value;
                        }
                    },
                ))
                .child(server_field(
                    ui,
                    format!("Source variable {}", index + 1),
                    origin.clone(),
                    move |form, value| {
                        if http {
                            form.headers[index].1 = value;
                        } else {
                            form.env[index].1 = value;
                        }
                    },
                ))
                .child(action(
                    format!("Remove mapping {}", index + 1),
                    edit_form(ui, move |form| {
                        if http {
                            form.headers.remove(index);
                        } else {
                            form.env.remove(index);
                        }
                    }),
                )),
        );
    }
    rows.child(view().items_start().child(action(
        "Add mapping",
        edit_form(ui, move |form| {
            if http {
                form.headers.push(Default::default());
            } else {
                form.env.push(Default::default());
            }
        }),
    )))
}

fn server_page(ui: &Ui, editor: &Editor, form: &ServerForm, id: &str) -> impl IntoElement + use<> {
    let mut body = view()
        .gap_3()
        .child(action("Back to MCP Library", navigate(ui, Page::Library)))
        .child(text("Edit server").text_xl())
        .child(server_field(ui, "Name", form.name.clone(), |f, v| {
            f.name = v
        }))
        .child(server_field(
            ui,
            "Description",
            form.description.clone(),
            |f, v| f.description = v,
        ))
        .child(text("Transport").text_sm())
        .child(ui::transport_field(form.http, {
            let ui = ui.clone();
            move |value: &str| {
                ui.edit(|workspace| {
                    if let Some(form) = &mut workspace.registry.draft {
                        form.http = value == "http";
                        workspace.registry.commit_fields();
                    }
                })
            }
        }));
    if form.http {
        body = body
            .child(server_field(
                ui,
                "Endpoint",
                form.endpoint.clone(),
                |f, v| f.endpoint = v,
            ))
            .child(server_field(
                ui,
                "Bearer token environment variable",
                form.bearer.clone(),
                |f, v| f.bearer = v,
            ))
            .child(mapping_rows(ui, &form.headers, true));
    } else {
        body = body.child(server_field(ui, "Command", form.command.clone(), |f, v| {
            f.command = v
        }));
        for (index, value) in form.args.iter().enumerate() {
            body = body.child(
                view()
                    .flex_row()
                    .items_end()
                    .gap_2()
                    .child(server_field(
                        ui,
                        format!("Argument {}", index + 1),
                        value.clone(),
                        move |f, v| f.args[index] = v,
                    ))
                    .child(action(
                        format!("Remove argument {}", index + 1),
                        edit_form(ui, move |f| {
                            f.args.remove(index);
                        }),
                    )),
            );
        }
        body = body
            .child(view().items_start().child(action(
                "Add argument",
                edit_form(ui, |f| f.args.push(String::new())),
            )))
            .child(mapping_rows(ui, &form.env, false));
    }
    body = body.child(text("Keep secrets out of commands, arguments, and endpoints.").text_sm());
    if !editor.stale && editor.snapshot.is_some() {
        let ui = ui.clone();
        let id = id.to_owned();
        body = body.child(view().items_start().child(action("Delete server", move || {
            ui.edit(|w| w.confirm_registry_delete(Delete::Server(id.clone())));
        })));
    }
    body
}

fn navigate(ui: &Ui, page: Page) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || ui.edit(|w| w.request(Destination::Registry(page.clone())))
}

pub(super) fn page(ui: &Ui, editor: &Editor) -> impl IntoElement + use<> {
    let mut body = view().p_5().gap_3().min_w_0();
    if let Ok(path) = &editor.path {
        body = body.child(
            text(path.display().to_string())
                .text_sm()
                .text_color(|| theme().muted_foreground),
        );
    }
    if let Some(error) = &editor.error {
        body = body.child(text(error.clone()).role(AccessibilityRole::Alert));
    }
    if editor.stale || editor.snapshot.is_none() {
        let ui = ui.clone();
        body = body.child(
            view()
                .items_start()
                .child(action("Reload", move || ui.edit(|w| w.registry.reload()))),
        );
    }
    if let (Page::Preset(id), Some(form)) = (&editor.page, &editor.preset_draft) {
        body = body.child(preset_page(ui, editor, id, form));
    } else if let (Page::Server(id), Some(form)) = (&editor.page, &editor.draft) {
        body = body.child(server_page(ui, editor, form, id));
    } else {
        body = body
            .child(text("MCP Library").text_xl())
            .child(text("Shared by all projects").text_sm());
        if let Some(registry) = editor.registry() {
            body = body.child(view().items_start().child(action("Add server", {
                let ui = ui.clone();
                move || ui.edit(|w| w.registry.add_server())
            })));
            if registry.servers.is_empty() {
                body = body.child(text("No MCP servers yet"));
            }
            let mut servers: Vec<_> = registry.servers.iter().collect();
            servers.sort_by_key(|(_, server)| server.name.as_deref());
            for (id, server) in servers {
                let name = label(server.name.as_deref(), "Unnamed server");
                body = body.child(
                    nsh_base::button()
                        .app_class(ui::PRESSABLE)
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .on_press(navigate(ui, Page::Server(id.clone())))
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .gap_2()
                                .child(text(name.to_owned()))
                                .child(text(transport(&server.connection))),
                        ),
                );
            }
        }
    }
    scroll().flex_1().child(body)
}

fn preset_page(ui: &Ui, editor: &Editor, id: &str, form: &PresetForm) -> impl IntoElement + use<> {
    let editable = !editor.stale && editor.snapshot.is_some();
    let name_ui = ui.clone();
    let description_ui = ui.clone();
    let mut page = view()
        .gap_3()
        .child(text("Preset details").text_xl())
        .child(ui::editor_field(
            "Name",
            form.name.clone(),
            move |value| {
                name_ui.edit_registry_text(|editor| {
                    if let Some(form) = &mut editor.preset_draft {
                        form.name = value.to_owned();
                    }
                });
            },
            blur_fields(ui),
            commit_fields(ui),
        ))
        .child(ui::editor_field(
            "Description",
            form.description.clone(),
            move |value| {
                description_ui.edit_registry_text(|editor| {
                    if let Some(form) = &mut editor.preset_draft {
                        form.description = value.to_owned();
                    }
                });
            },
            blur_fields(ui),
            commit_fields(ui),
        ));
    page = page.child(
        view()
            .flex_row()
            .justify_between()
            .child(text("Members").font_weight(FontWeight::SEMIBOLD))
            .child(text("Enabled").text_sm()),
    );
    if let Some(registry) = editor.registry()
        && let Some(preset) = registry.presets.get(id)
    {
        if registry.servers.is_empty() {
            page = page.child(text(
                "Add a server in MCP Library to include it in this preset.",
            ));
        }
        let mut servers: Vec<_> = registry.servers.iter().collect();
        servers.sort_by_key(|(_, server)| server.name.as_deref());
        for (server_id, server) in servers {
            let name = label(server.name.as_deref(), "Unnamed server");
            let enabled = preset.members.contains(server_id);
            let event_ui = ui.clone();
            let preset_id = id.to_owned();
            let item_id = server_id.clone();
            let row = view()
                .flex_row()
                .items_center()
                .gap_3()
                .px_2()
                .child(text(name.to_owned()).flex_1())
                .child(text(transport(&server.connection)).text_sm());
            page = page.child(if editable {
                row.child(ui::enable_switch(
                    "preset-member",
                    format!("Enable {name}"),
                    enabled,
                    move |value| {
                        event_ui.edit(|w| w.registry.set_member(&preset_id, &item_id, *value));
                    },
                ))
            } else {
                row.child(text(if enabled { "Enabled" } else { "Disabled" }))
            });
            if let Some((key, message)) = &editor.member_error
                && key == server_id
            {
                page = page.child(text(message.clone()).role(AccessibilityRole::Alert));
            }
        }
    }
    page
}

pub(super) fn preset_list(ui: &Ui, editor: &Editor, visible: bool) -> impl IntoElement + use<> {
    let mut list = view().gap_1();
    if let Some(registry) = editor.registry() {
        let mut presets: Vec<_> = registry.presets.iter().collect();
        presets.sort_by_key(|(_, preset)| preset.name.as_deref());
        for (id, preset) in presets {
            let name = label(preset.name.as_deref(), "Unnamed preset");
            let selected = visible && matches!(&editor.page, Page::Preset(active) if active == id);
            let remove = ui.clone();
            let id_to_remove = id.clone();
            list = list.child(
                view()
                    .group()
                    .flex_row()
                    .items_center()
                    .rounded_md()
                    .bg(if selected {
                        ui::SELECTED_PROJECT
                    } else {
                        ui::SIDEBAR_SURFACE
                    })
                    .child(
                        nsh_base::button()
                            .app_class(ui::SIDEBAR_PRESSABLE)
                            .hover(|style| style.bg(ui::SIDEBAR_HOVER))
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .selected(selected)
                            .on_press(navigate(ui, Page::Preset(id.clone())))
                            .child(text(name.to_owned())),
                    )
                    .child(ui::preset_trash(name.to_owned(), move || {
                        remove.edit(|w| {
                            w.confirm_registry_delete(Delete::Preset(id_to_remove.clone()))
                        });
                    })),
            );
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RegistryPrompt, Workspace};

    #[test]
    fn add_preset_waits_for_dirty_draft_confirmation() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.toml");
        let mut workspace = Workspace {
            registry: Editor::with_path(Ok(path.clone())),
            ..Workspace::default()
        };
        workspace.request(Destination::Registry(Page::Library));
        workspace.registry.add_server();
        let before = std::fs::read(&path).unwrap();
        workspace.registry.draft.as_mut().unwrap().name.clear();
        workspace.request(Destination::AddPreset);
        assert!(matches!(
            workspace.registry_prompt.take(),
            Some(RegistryPrompt::Discard(_))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(workspace.registry.draft.as_ref().unwrap().name.is_empty());
        workspace.request(Destination::AddPreset);
        let Some(RegistryPrompt::Discard(destination)) = workspace.registry_prompt.take() else {
            panic!("missing discard prompt");
        };
        workspace.navigate(destination);
        assert!(matches!(workspace.registry.page, Page::Preset(_)));
        assert_eq!(workspace.registry.registry().unwrap().presets.len(), 1);
    }

    #[test]
    fn adding_a_server_saves_defaults_and_opens_its_editor() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.toml");
        let mut editor = Editor::with_path(Ok(path.clone()));
        editor.add_server();
        let Page::Server(id) = editor.page.clone() else {
            panic!("expected the newly saved server editor");
        };
        let saved = Snapshot::read(&path).unwrap();
        let server = &saved.registry().servers[&id];
        assert_eq!(server.name.as_deref(), Some("New server"));
        assert!(
            matches!(&server.connection, Connection::Stdio { command, .. } if command == "false")
        );
        assert!(!editor.dirty());

        editor.add_server();
        let Page::Server(second) = &editor.page else {
            panic!("expected the second saved server editor");
        };
        assert_ne!(&id, second);
        assert_eq!(
            editor.registry().unwrap().servers[second].name.as_deref(),
            Some("New server 2")
        );
        editor.open(Page::Server(id.clone()));

        editor.draft.as_mut().unwrap().name = "Research".into();
        editor.commit_fields();
        let saved = Snapshot::read(&path).unwrap();
        assert_eq!(saved.registry().servers.len(), 2);
        assert_eq!(
            saved.registry().servers[&id].name.as_deref(),
            Some("Research")
        );

        editor.draft.as_mut().unwrap().http = true;
        editor.commit_fields();
        assert!(matches!(
            Snapshot::read(&path).unwrap().registry().servers[&id].connection,
            Connection::Stdio { .. }
        ));
        editor.draft.as_mut().unwrap().endpoint = "https://example.invalid/mcp".into();
        editor.commit_fields();
        assert!(matches!(
            Snapshot::read(&path).unwrap().registry().servers[&id].connection,
            Connection::Http { .. }
        ));
        assert!(!editor.dirty());
    }

    #[test]
    fn membership_saves_preserve_preset_metadata_draft() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.toml");
        let mut editor = Editor::with_path(Ok(path.clone()));
        editor.add_server();
        let server = editor.draft.as_mut().unwrap();
        server.name = "Search".into();
        server.command = "search-mcp".into();
        editor.save_server();
        let server = editor
            .registry()
            .unwrap()
            .servers
            .keys()
            .next()
            .unwrap()
            .clone();
        assert!(editor.add_preset(), "{:?}", editor.error());
        let Page::Preset(preset) = editor.page.clone() else {
            panic!("no preset selected");
        };
        editor.preset_draft.as_mut().unwrap().name = "Research".into();
        editor.set_member(&preset, &server, true);
        assert_eq!(editor.preset_draft.as_ref().unwrap().name, "Research");
        assert!(
            Snapshot::read(&path).unwrap().registry().presets[&preset]
                .members
                .contains(&server)
        );
        editor.commit_fields();
        assert_eq!(
            editor.registry().unwrap().presets[&preset].name.as_deref(),
            Some("Research")
        );

        Snapshot::read(&path)
            .unwrap()
            .save(Edit::AddPreset)
            .unwrap();
        editor.set_member(&preset, &server, false);
        assert!(editor.stale);
        assert!(editor.member_error.is_some());
        assert!(
            editor.registry().unwrap().presets[&preset]
                .members
                .contains(&server)
        );
    }
}
