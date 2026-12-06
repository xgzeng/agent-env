//! Per-user MCP Library workspace and definition forms.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agent_env::mcp::commands;
use agent_env::mcp::registry::{
    Connection, Registry, RegistryError, Server, Transport,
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
    path: Result<PathBuf, String>,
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
    transport: Transport,
    command_line: String,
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
            transport: server.connection.transport(),
            ..Self::default()
        };
        match &server.connection {
            Connection::Stdio { command, args, env } => {
                form.command_line = shell_words::join(
                    std::iter::once(command.as_str()).chain(args.iter().map(String::as_str)),
                );
                form.env = env.iter().map(|(a, b)| (a.clone(), b.clone())).collect();
            }
            Connection::Http {
                url,
                bearer_token_env_var,
                header_env,
            } => {
                form.endpoint.clone_from(url);
                form.bearer = bearer_token_env_var.clone().unwrap_or_default();
                form.headers = header_env
                    .iter()
                    .map(|(a, b)| (a.clone(), b.clone()))
                    .collect();
            }
        }
        form.mapping_rows_mut(form.transport == Transport::Http)
            .push(Default::default());
        form
    }
}

fn optional(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_owned())
}

fn mapping_complete(row: &(String, String)) -> bool {
    !row.0.trim().is_empty() && !row.1.trim().is_empty()
}

fn mappings(rows: &[(String, String)]) -> Result<BTreeMap<String, String>, String> {
    let Some(((destination, source), rows)) = rows.split_last() else {
        return Ok(BTreeMap::new());
    };
    if !destination.trim().is_empty() || !source.trim().is_empty() {
        return Err("Add the mapping in the last row with the plus button before saving.".into());
    }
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
    fn mapping_rows_mut(&mut self, http: bool) -> &mut Vec<(String, String)> {
        if http {
            &mut self.headers
        } else {
            &mut self.env
        }
    }

    fn update_mapping(
        &mut self,
        http: bool,
        index: usize,
        column: fn(&mut (String, String)) -> &mut String,
        value: String,
    ) -> bool {
        let rows = self.mapping_rows_mut(http);
        let Some(row) = rows.get_mut(index) else {
            return false;
        };
        *column(row) = value;
        mapping_complete(row)
    }

    fn add_mapping(&mut self, http: bool) -> bool {
        let rows = self.mapping_rows_mut(http);
        if !rows.last().is_some_and(mapping_complete) {
            return false;
        }
        rows.push(Default::default());
        true
    }

    fn server(&self) -> Result<Server, String> {
        let connection = if self.transport == Transport::Http {
            Connection::Http {
                url: self.endpoint.trim().into(),
                bearer_token_env_var: optional(self.bearer.trim()),
                header_env: mappings(&self.headers)?,
            }
        } else {
            let mut words = shell_words::split(&self.command_line)
                .map_err(|_| "Close the quoted command or argument before saving.")?
                .into_iter();
            let command = words.next().ok_or("Enter a command.")?;
            Connection::Stdio {
                command,
                args: words.collect(),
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

fn editor_error(error: Error) -> String {
    match error {
        Error::Registry(RegistryError::Malformed { reason, .. }) => {
            format!("Invalid MCP registry. {reason}.")
        }
        Error::Registry(RegistryError::Unreadable { source, .. }) => {
            format!("Unable to read the MCP registry. {source}.")
        }
        other => other.to_string(),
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
            .and_then(|path| Snapshot::read(path).map_err(editor_error))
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
                Err(editor_error(error))
            }
        }
    }

    /// Persist valid metadata edits for the active preset.
    pub fn commit_preset_fields(&mut self) {
        if !self.stale && matches!(self.page, Page::Preset(_)) && self.dirty() {
            self.save_preset();
        }
    }

    fn save_server(&mut self) {
        let (Page::Server(id), Some(form)) = (&self.page, &self.draft) else {
            return;
        };
        let id = id.clone();
        match form.server() {
            Ok(server) => match self.save(Edit::Server(Some(&id), server)) {
                Ok(_) => self.open(Page::Library),
                Err(error) => self.error = Some(error),
            },
            Err(error) => self.error = Some(error),
        }
    }

    pub fn add_server(&mut self, transport: Transport) {
        match self.save(Edit::AddServer(transport)) {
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

fn edit_form(ui: &Ui, f: impl Fn(&mut ServerForm) + 'static) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || {
        ui.edit(|workspace| {
            if let Some(form) = workspace.registry.draft.as_mut() {
                f(form);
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

fn commit_preset_fields(ui: &Ui) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || apply_preset_commit(&ui)
}

fn apply_preset_commit(ui: &Ui) {
    let should_commit = {
        let workspace = ui.workspace.borrow();
        workspace.registry_prompt.is_none()
            && workspace.registry_active
            && matches!(workspace.registry.page, Page::Preset(_))
            && workspace.registry.dirty()
    };
    if should_commit {
        ui.edit(|workspace| workspace.registry.commit_preset_fields());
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
                apply_preset_commit(&ui);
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
    ui::editor_field(label, value, update_field(ui, update), || (), || ())
}

fn mapping_rows(ui: &Ui, items: &[(String, String)], http: bool) -> impl IntoElement + use<> {
    use nsh_base::{table, table_body, table_cell, table_head, table_header, table_row};

    let title = if http { "Headers" } else { "Environment" };
    let destination_label = if http { "Header" } else { "Child variable" };
    let header = table_header().child(
        table_row()
            .gap_2()
            .pb_1()
            .child(
                table_head()
                    .flex_1()
                    .min_w_0()
                    .child(text(destination_label).text_sm()),
            )
            .child(
                table_head()
                    .flex_1()
                    .min_w_0()
                    .child(text("Source variable").text_sm()),
            )
            .child(view().w_8()),
    );
    let initial = items.to_vec();
    let count = signal(initial.len());
    let ui = ui.clone();
    // The mounted list only grows at the end. Deletion rebuilds it from the draft.
    let body = table_body().gap_2().child(each(
        move || (0..count.get()).collect::<Vec<_>>(),
        |index| *index,
        move |row, _| {
            let index = row.get_untracked();
            let values = initial.get(index).cloned().unwrap_or_default();
            let ready = signal(mapping_complete(&values));
            let (destination, origin) = values;
            let input =
                |label: String, value: String, column: fn(&mut (String, String)) -> &mut String| {
                    let ui = ui.clone();
                    ui::editor_input(
                        label,
                        value,
                        move |value: &str| {
                            let complete = ui.edit_registry_text(|editor| {
                                editor.draft.as_mut().is_some_and(|form| {
                                    form.update_mapping(http, index, column, value.to_owned())
                                })
                            });
                            ready.set(complete);
                        },
                        || (),
                        || (),
                    )
                };
            let remove = ui.clone();
            let add = ui.clone();
            table_row()
                .gap_2()
                .child(table_cell().flex_1().min_w_0().child(input(
                    format!("{destination_label} {}", index + 1),
                    destination,
                    |row| &mut row.0,
                )))
                .child(table_cell().flex_1().min_w_0().child(input(
                    format!("Source variable {}", index + 1),
                    origin,
                    |row| &mut row.1,
                )))
                .child(
                    table_cell().w_8().flex_shrink_0().child(
                        when(
                            move || index + 1 < count.get(),
                            move || {
                                ui::remove_mapping(
                                    index,
                                    edit_form(&remove, move |form| {
                                        form.mapping_rows_mut(http).remove(index);
                                    }),
                                )
                                .into_element()
                            },
                        )
                        .otherwise(move || {
                            let ui = add.clone();
                            ui::add_mapping(ready, move || {
                                let added = ui.edit_registry_text(|editor| {
                                    editor
                                        .draft
                                        .as_mut()
                                        .is_some_and(|form| form.add_mapping(http))
                                });
                                if added {
                                    count.update(|count| *count += 1);
                                }
                            })
                            .into_element()
                        }),
                    ),
                )
        },
    ));
    view()
        .gap_2()
        .child(text(title))
        .child(table().accessibility_label(title).child(header).child(body))
}

fn server_page(ui: &Ui, editor: &Editor, form: &ServerForm) -> impl IntoElement + use<> {
    let mut body = view()
        .gap_3()
        .child(action("Back to MCP Library", navigate(ui, Page::Library)))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(ui::transport_icon(form.transport))
                .child(text("Edit server").text_xl()),
        )
        .child(server_field(ui, "Name", form.name.clone(), |f, v| {
            f.name = v
        }))
        .child(server_field(
            ui,
            "Description",
            form.description.clone(),
            |f, v| f.description = v,
        ));
    if form.transport == Transport::Http {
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
        body = body
            .child(server_field(
                ui,
                "Command and arguments",
                form.command_line.clone(),
                |form, value| {
                    form.command_line = value;
                },
            ))
            .child(
                text("Quote arguments that contain spaces.")
                    .text_sm()
                    .text_color(|| theme().muted_foreground),
            )
            .child(mapping_rows(ui, &form.env, false));
    }
    let cancel = ui.clone();
    let save = ui.clone();
    body.child(text("Keep secrets out of commands, arguments, and endpoints.").text_sm())
        .child(
            view()
                .flex_row()
                .justify_end()
                .gap_2()
                .child(action("Cancel", move || {
                    cancel.edit(|w| w.registry.open(Page::Library))
                }))
                .child(
                    nsh_base::button()
                        .app_class(ui::PRESSABLE)
                        .disabled(editor.stale || editor.snapshot.is_none())
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(ui::SAVE_SURFACE)
                        .text_color(ui::SAVE_FOREGROUND)
                        .on_press(move || save.edit(|w| w.registry.save_server()))
                        .child(text("Save")),
                ),
        )
}

fn navigate(ui: &Ui, page: Page) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || ui.edit(|w| w.request(Destination::Registry(page.clone())))
}

pub(super) fn page(ui: &Ui, editor: &Editor) -> impl IntoElement + use<> {
    let mut body = view().p_5().gap_3().min_w_0();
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
    } else if let (Page::Server(_), Some(form)) = (&editor.page, &editor.draft) {
        body = body.child(server_page(ui, editor, form));
    } else {
        body = body.child(text("MCP Library").text_xl());
        if let Some(registry) = editor.registry() {
            let mut add = view().flex_row().flex_wrap().gap_2();
            for (transport, label) in [
                (Transport::Stdio, "Add stdio server"),
                (Transport::Http, "Add HTTP server"),
            ] {
                let ui = ui.clone();
                add = add.child(action(label, move || {
                    ui.edit(|w| w.registry.add_server(transport))
                }));
            }
            body = body.child(add);
            if registry.servers.is_empty() {
                body = body.child(text("No MCP servers yet"));
            }
            let mut servers: Vec<_> = registry.servers.iter().collect();
            servers.sort_by_key(|(_, server)| server.name.as_deref());
            for (id, server) in servers {
                let name = label(server.name.as_deref(), "Unnamed server");
                let delete = ui.clone();
                let server_id = id.clone();
                body = body.child(
                    view()
                        .key(id.clone())
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            nsh_base::button()
                                .app_class(ui::PRESSABLE)
                                .flex_1()
                                .min_w_0()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .on_press(navigate(ui, Page::Server(id.clone())))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(ui::transport_icon(server.connection.transport()))
                                        .child(text(name.to_owned()).truncate()),
                                ),
                        )
                        .child(ui::server_actions(name, editor.stale, move || {
                            delete.edit(|w| {
                                w.confirm_registry_delete(Delete::Server(server_id.clone()))
                            });
                        })),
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
            commit_preset_fields(ui),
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
            commit_preset_fields(ui),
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
                .child(ui::transport_icon(server.connection.transport()))
                .child(text(name.to_owned()).flex_1());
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
        workspace.registry.add_server(Transport::Stdio);
        let before = std::fs::read(&path).unwrap();
        workspace.registry.draft.as_mut().unwrap().name = "Unsaved server".into();
        workspace.request(Destination::AddPreset);
        assert!(matches!(
            workspace.registry_prompt.take(),
            Some(RegistryPrompt::Discard(_))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(
            workspace.registry.draft.as_ref().unwrap().name,
            "Unsaved server"
        );
        workspace.request(Destination::AddPreset);
        let Some(RegistryPrompt::Discard(destination)) = workspace.registry_prompt.take() else {
            panic!("missing discard prompt");
        };
        workspace.navigate(destination);
        assert!(matches!(workspace.registry.page, Page::Preset(_)));
        assert_eq!(workspace.registry.registry().unwrap().presets.len(), 1);
    }

    #[test]
    fn registry_errors_keep_the_config_path_private() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.toml");
        std::fs::write(&path, "malformed = [").unwrap();
        let mut editor = Editor::with_path(Ok(path.clone()));
        let message = editor.error().unwrap();
        assert!(message.contains("malformed TOML"));
        assert!(!message.contains("mcp.toml"));

        std::fs::remove_file(path).unwrap();
        editor.reload();
        editor.add_server(Transport::Http);
        editor.draft.as_mut().unwrap().endpoint = "invalid endpoint".into();
        editor.save_server();
        let message = editor.error().unwrap();
        assert!(message.contains("invalid HTTP endpoint"));
        assert!(!message.contains("mcp.toml"));
    }

    #[test]
    fn mapping_tables_require_an_explicit_add_before_saving() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.toml");
        let mut editor = Editor::with_path(Ok(path.clone()));

        for (transport, destination) in [
            (Transport::Stdio, "CHILD_TOKEN"),
            (Transport::Http, "X-Token"),
        ] {
            let http = transport == Transport::Http;
            editor.add_server(transport);
            let Page::Server(id) = editor.page.clone() else {
                panic!("expected the newly created server editor");
            };
            let before = std::fs::read(&path).unwrap();
            let form = editor.draft.as_mut().unwrap();
            assert_eq!(
                form.mapping_rows_mut(http).as_slice(),
                &[(String::new(), String::new())]
            );
            assert!(!form.add_mapping(http));
            assert!(!form.update_mapping(http, 0, |row| &mut row.0, destination.into()));
            assert!(!form.add_mapping(http));
            assert!(form.update_mapping(http, 0, |row| &mut row.1, "SOURCE_TOKEN".into()));
            assert_eq!(form.mapping_rows_mut(http).len(), 1);
            assert!(form.server().is_err());
            assert!(form.add_mapping(http));
            assert_eq!(form.mapping_rows_mut(http).len(), 2);
            assert!(form.update_mapping(http, 0, |row| &mut row.1, "NEW_TOKEN".into()));
            assert_eq!(form.mapping_rows_mut(http).len(), 2);
            assert_eq!(std::fs::read(&path).unwrap(), before);

            editor.save_server();
            let saved = Snapshot::read(&path).unwrap();
            let mappings = match &saved.registry().servers[&id].connection {
                Connection::Stdio { env, .. } => env,
                Connection::Http { header_env, .. } => header_env,
            };
            assert_eq!(mappings.len(), 1);
            assert_eq!(mappings[destination], "NEW_TOKEN");
        }
    }

    #[test]
    fn command_line_round_trips_literal_arguments() {
        let server = Server {
            name: Some("Search".into()),
            description: None,
            connection: Connection::Stdio {
                command: "/path with spaces/server".into(),
                args: vec![
                    "--flag".into(),
                    "two words".into(),
                    String::new(),
                    "one' two\"".into(),
                    "#literal".into(),
                    "$TOKEN".into(),
                ],
                env: [("CHILD_TOKEN".into(), "SOURCE_TOKEN".into())].into(),
            },
        };
        let mut form = ServerForm::from(&server);
        assert_eq!(form.server().unwrap(), server);
        form.command_line = "server 'not closed".into();
        assert!(form.server().is_err());
        form.command_line = " ".into();
        assert!(form.server().is_err());
    }

    #[test]
    fn adding_a_server_saves_defaults_and_opens_its_editor() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.toml");
        let mut editor = Editor::with_path(Ok(path.clone()));
        editor.add_server(Transport::Stdio);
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

        editor.add_server(Transport::Stdio);
        let Page::Server(second) = &editor.page else {
            panic!("expected the second saved server editor");
        };
        assert_ne!(&id, second);
        assert_eq!(
            editor.registry().unwrap().servers[second].name.as_deref(),
            Some("New server 2")
        );
        editor.open(Page::Server(id.clone()));
        let saved = std::fs::read(&path).unwrap();
        editor.draft.as_mut().unwrap().name = "Discarded".into();
        editor.commit_preset_fields();
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        editor.open(Page::Library);
        assert_eq!(std::fs::read(&path).unwrap(), saved);

        editor.open(Page::Server(id.clone()));
        editor.draft.as_mut().unwrap().name = "Research".into();
        editor.save_server();
        assert!(matches!(editor.page, Page::Library));
        let saved = Snapshot::read(&path).unwrap();
        assert_eq!(saved.registry().servers.len(), 2);
        assert_eq!(
            saved.registry().servers[&id].name.as_deref(),
            Some("Research")
        );

        editor.add_server(Transport::Http);
        let Page::Server(http) = editor.page.clone() else {
            panic!("expected the HTTP server editor");
        };
        let saved = Snapshot::read(&path).unwrap();
        assert_eq!(
            saved.registry().servers[&http].connection.transport(),
            Transport::Http
        );
        editor.draft.as_mut().unwrap().endpoint = "https://example.invalid/mcp".into();
        editor.save_server();
        assert!(matches!(
            &Snapshot::read(&path).unwrap().registry().servers[&http].connection,
            Connection::Http { url, .. } if url == "https://example.invalid/mcp"
        ));
        assert!(!editor.dirty());
    }

    #[test]
    fn membership_saves_preserve_preset_metadata_draft() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.toml");
        let mut editor = Editor::with_path(Ok(path.clone()));
        editor.add_server(Transport::Stdio);
        let server = editor.draft.as_mut().unwrap();
        server.name = "Search".into();
        server.command_line = "search-mcp".into();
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
        editor.commit_preset_fields();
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
