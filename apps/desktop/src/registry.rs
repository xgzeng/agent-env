//! Per-user MCP Library workspace and definition forms.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agent_env::mcp::commands;
use agent_env::mcp::probe;
use agent_env::mcp::registry::{
    Connection, Registry, RegistryError, Server, Transport,
    editor::{Edit, Error, Snapshot},
};
use nsh_base::theme;
use nsh_core::prelude::*;

use super::{Destination, Ui, action, mcp_inspector, ui};

#[derive(Clone, Default, PartialEq)]
pub(super) struct Filter {
    query: String,
    transport: Option<Transport>,
}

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

#[derive(Clone)]
struct ProbeState {
    run_id: u64,
    server_name: String,
    running: bool,
    outcome: Option<probe::ProbeOutcome>,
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
    probe: Option<ProbeState>,
    probe_seq: u64,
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
            probe: None,
            probe_seq: 0,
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
        self.probe = None;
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

    pub fn save_server(&mut self) -> bool {
        let (Page::Server(id), Some(form)) = (&self.page, &self.draft) else {
            return false;
        };
        let id = id.clone();
        match form.server() {
            Ok(server) => match self.save(Edit::Server(Some(&id), server)) {
                Ok(_) => {
                    self.open(Page::Library);
                    true
                }
                Err(error) => {
                    self.error = Some(error);
                    false
                }
            },
            Err(error) => {
                self.error = Some(error);
                false
            }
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

fn poll_probe(ui: Ui, run_id: u64, slot: Arc<Mutex<Option<probe::ProbeOutcome>>>) {
    let poll_ui = ui.clone();
    ui.set_timeout(std::time::Duration::from_millis(50), move || {
        let done = slot.lock().ok().and_then(|mut guard| guard.take());
        if let Some(outcome) = done {
            poll_ui.edit(|w| {
                if let Some(state) = &mut w.registry.probe
                    && state.run_id == run_id
                {
                    state.running = false;
                    state.outcome = Some(outcome);
                }
            });
        } else {
            let still_active = poll_ui
                .workspace
                .borrow()
                .registry
                .probe
                .as_ref()
                .is_some_and(|s| s.run_id == run_id && s.running);
            if still_active {
                poll_probe(poll_ui, run_id, slot);
            }
        }
    });
}

fn start_probe(ui: &Ui, server_name: String, server: Server) {
    let mut run_id = 0;
    ui.edit(|w| {
        w.registry.probe_seq += 1;
        run_id = w.registry.probe_seq;
        w.registry.probe = Some(ProbeState {
            run_id,
            server_name: server_name.clone(),
            running: true,
            outcome: None,
        });
    });
    let slot: Arc<Mutex<Option<probe::ProbeOutcome>>> = Arc::new(Mutex::new(None));
    let worker_slot = Arc::clone(&slot);
    std::thread::spawn(move || {
        let outcome = probe::check_server(&server, probe::DEFAULT_TIMEOUT);
        if let Ok(mut guard) = worker_slot.lock() {
            *guard = Some(outcome);
        }
    });
    poll_probe(ui.clone(), run_id, slot);
}

fn probe_banner(
    state: &ProbeState,
    current_name: Option<&str>,
    apply_name_ui: Option<Ui>,
) -> impl IntoElement + use<> {
    let entry_name = current_name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| state.server_name.trim());

    if !state.running
        && let Some(outcome) = &state.outcome
        && outcome.ok
    {
        let reported = outcome
            .server_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty());
        let matches_entry = reported.is_some_and(|r| !entry_name.is_empty() && r == entry_name);
        let version = outcome
            .server_version
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let tools_part = match outcome.tool_count {
            Some(1) => " · 1 tool".to_owned(),
            Some(n) => format!(" · {n} tools"),
            None => String::new(),
        };

        if matches_entry {
            let version_part = version.map(|v| format!(" · {v}")).unwrap_or_default();
            let label = format!(
                "{entry_name} · Connected{version_part}{tools_part} ({} ms)",
                outcome.elapsed.as_millis()
            );
            return view()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(ui::SUCCESS_SURFACE)
                .role(AccessibilityRole::Alert)
                .child(
                    text(label)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ui::SUCCESS_FOREGROUND),
                );
        }

        if let Some(reported) = reported
            && let Some(ui) = apply_name_ui
        {
            let prefix = if entry_name.is_empty() {
                "Connected · ".to_owned()
            } else {
                format!("{entry_name} · Connected · ")
            };
            let version_part = version.map(|v| format!(" {v}")).unwrap_or_default();
            let suffix = format!(
                "{version_part}{tools_part} ({} ms)",
                outcome.elapsed.as_millis()
            );
            let reported_owned = reported.to_owned();
            let reported_for_click = reported_owned.clone();
            return view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(ui::SUCCESS_SURFACE)
                .role(AccessibilityRole::Alert)
                .child(
                    text(prefix)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ui::SUCCESS_FOREGROUND),
                )
                .child(
                    nsh_base::button()
                        .app_class(ui::PRESSABLE)
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded_sm()
                        .border_b_1()
                        .border_color(ui::SUCCESS_FOREGROUND)
                        .tooltip(nsh_base::tooltip().child(text("Use as server name")))
                        .accessibility_label(format!("Use {reported_owned} as server name"))
                        .on_press(move || {
                            let name = reported_for_click.clone();
                            ui.edit(move |w| {
                                if let Some(draft) = &mut w.registry.draft {
                                    draft.name = name.clone();
                                }
                                if let Some(probe_state) = &mut w.registry.probe {
                                    probe_state.server_name = name;
                                }
                            });
                        })
                        .child(
                            text(reported_owned)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ui::SUCCESS_FOREGROUND),
                        ),
                )
                .child(
                    text(suffix)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ui::SUCCESS_FOREGROUND),
                );
        }
    }

    let (bg, fg, label) = if state.running {
        (
            ui::PENDING_SURFACE,
            ui::PENDING_FOREGROUND,
            format!("Checking {}…", state.server_name),
        )
    } else if let Some(outcome) = &state.outcome {
        let prefix = if entry_name.is_empty() {
            String::new()
        } else {
            format!("{entry_name} · ")
        };
        if outcome.ok {
            (
                ui::SUCCESS_SURFACE,
                ui::SUCCESS_FOREGROUND,
                format!("{prefix}{}", outcome.message),
            )
        } else {
            (
                ui::ERROR_SURFACE,
                ui::ERROR_FOREGROUND,
                format!("{prefix}{}", outcome.message),
            )
        }
    } else {
        (ui::PENDING_SURFACE, ui::PENDING_FOREGROUND, String::new())
    };
    view()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(bg)
        .role(AccessibilityRole::Alert)
        .child(
            text(label)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg),
        )
}

fn server_summary(server: &Server) -> String {
    match &server.connection {
        Connection::Stdio { command, args, .. } => {
            let line = shell_words::join(
                std::iter::once(command.as_str()).chain(args.iter().map(String::as_str)),
            );
            format!("$ {line}")
        }
        Connection::Http { url, .. } => url.clone(),
    }
}

fn server_meta(server: &Server) -> Option<String> {
    match &server.connection {
        Connection::Stdio { env, .. } => {
            let n = env.len();
            (n > 0).then(|| {
                if n == 1 {
                    "1 env var".to_owned()
                } else {
                    format!("{n} env vars")
                }
            })
        }
        Connection::Http {
            bearer_token_env_var,
            header_env,
            ..
        } => {
            let mut parts = Vec::new();
            let n = header_env.len();
            if n > 0 {
                parts.push(if n == 1 {
                    "1 header".to_owned()
                } else {
                    format!("{n} headers")
                });
            }
            if bearer_token_env_var.is_some() {
                parts.push("Bearer token".to_owned());
            }
            (!parts.is_empty()).then(|| parts.join(" · "))
        }
    }
}

fn preset_names_for<'a>(registry: &'a Registry, server_id: &str) -> Vec<&'a str> {
    let mut names: Vec<_> = registry
        .presets
        .values()
        .filter(|preset| preset.members.contains(server_id))
        .map(|preset| label(preset.name.as_deref(), "Unnamed preset"))
        .collect();
    names.sort_unstable();
    names
}

fn mapping_rows(ui: &Ui, items: &[(String, String)], http: bool) -> impl IntoElement + use<> {
    use nsh_base::{table, table_body, table_cell, table_head, table_header, table_row};

    let title = if http { "Headers" } else { "Environment" };
    let hint = if http {
        "Send a header whose value comes from a shell variable"
    } else {
        "Map a child process variable to one in your shell"
    };
    let destination_label = if http { "Header" } else { "Child variable" };
    let dest_placeholder = if http { "X-Header-Name" } else { "NAME" };
    let header = table_header().child(
        table_row()
            .gap_2()
            .pb_1()
            .child(
                table_head().flex_1().min_w_0().child(
                    text(destination_label)
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
            )
            .child(view().w_4().flex_shrink_0())
            .child(
                table_head().flex_1().min_w_0().child(
                    text("Source variable")
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
            )
            .child(view().w_8().flex_shrink_0()),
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
            let is_new_row = index + 1 == initial.len();
            let (destination, origin) = values;
            let input = |label: String,
                         value: String,
                         placeholder: &'static str,
                         column: fn(&mut (String, String)) -> &mut String| {
                let ui = ui.clone();
                ui::mapping_input(label, value, placeholder, is_new_row, move |value: &str| {
                    let complete = ui.edit_registry_text(|editor| {
                        editor.draft.as_mut().is_some_and(|form| {
                            form.update_mapping(http, index, column, value.to_owned())
                        })
                    });
                    ready.set(complete);
                })
            };
            let remove = ui.clone();
            let add = ui.clone();
            table_row()
                .items_center()
                .gap_2()
                .child(table_cell().flex_1().min_w_0().child(input(
                    format!("{destination_label} {}", index + 1),
                    destination,
                    dest_placeholder,
                    |row| &mut row.0,
                )))
                .child(ui::mapping_arrow())
                .child(table_cell().flex_1().min_w_0().child(input(
                    format!("Source variable {}", index + 1),
                    origin,
                    "SOURCE",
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
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    text(title)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(
                    text(hint)
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(table().accessibility_label(title).child(header).child(body))
}

fn server_page(ui: &Ui, editor: &Editor, form: &ServerForm) -> impl IntoElement + use<> {
    let breadcrumb_name = if form.name.trim().is_empty() {
        "Unnamed server".to_owned()
    } else {
        form.name.clone()
    };
    let breadcrumb = ui::breadcrumb_subpage(
        ui,
        "Library",
        "MCP",
        "Back to MCP Library",
        navigate(ui, Page::Library),
        breadcrumb_name,
    );

    let header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(ui::transport_tile(form.transport, 40.0, 20.0, true))
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(ui::inline_header_input(
                    "Name",
                    form.name.clone(),
                    "Server name",
                    true,
                    update_field(ui, |f, v| f.name = v),
                    || (),
                    || (),
                ))
                .child(ui::inline_header_input(
                    "Description",
                    form.description.clone(),
                    "Add a description",
                    false,
                    update_field(ui, |f, v| f.description = v),
                    || (),
                    || (),
                )),
        )
        .child(ui::transport_badge(form.transport, true));

    let section_title = if form.transport == Transport::Http {
        "CONNECTION"
    } else {
        "COMMAND"
    };
    let mut card = view()
        .p_4()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            text(section_title)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        );

    if form.transport == Transport::Http {
        card = card
            .child(
                view()
                    .gap(px(10.0))
                    .child(ui::inline_row_field(
                        "Endpoint",
                        form.endpoint.clone(),
                        "https://example.com/mcp",
                        Some(Transport::Http),
                        update_field(ui, |f, v| f.endpoint = v),
                    ))
                    .child(ui::inline_row_field(
                        "Bearer Token",
                        form.bearer.clone(),
                        "Environment variable name",
                        None,
                        update_field(ui, |f, v| f.bearer = v),
                    )),
            )
            .child(mapping_rows(ui, &form.headers, true));
    } else {
        card = card
            .child(
                view()
                    .gap_1()
                    .child(
                        text("Command and arguments")
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(ui::command_input(
                        "Command and arguments",
                        form.command_line.clone(),
                        update_field(ui, |form, value| form.command_line = value),
                    ))
                    .child(
                        text("Quote arguments that contain spaces.")
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground),
                    ),
            )
            .child(mapping_rows(ui, &form.env, false));
    }

    let mut content = view().px(px(28.0)).pt_5().pb_5().gap(px(14.0)).min_w_0();
    if let Some(error) = &editor.error {
        content = content.child(text(error.clone()).role(AccessibilityRole::Alert));
    }
    if editor.stale || editor.snapshot.is_none() {
        let ui = ui.clone();
        content = content.child(
            view()
                .items_start()
                .child(action("Reload", move || ui.edit(|w| w.registry.reload()))),
        );
    }
    content = content.child(breadcrumb).child(header);
    if let Some(probe_state) = &editor.probe {
        content = content.child(probe_banner(
            probe_state,
            Some(&form.name),
            Some(ui.clone()),
        ));
    }
    content = content.child(card);

    let cancel = ui.clone();
    let inspect_ui = ui.clone();
    let check_ui = ui.clone();
    let save = ui.clone();
    let checking = editor.probe.as_ref().is_some_and(|p| p.running);
    let server_id = match &editor.page {
        Page::Server(id) => id.clone(),
        _ => String::new(),
    };
    let footer = view()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_3()
        .px(px(28.0))
        .py_3()
        .border_t_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(ui::warning_icon())
        .child(
            text("Keep secrets out of commands, arguments, and endpoints.")
                .flex_1()
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            nsh_base::button()
                .app_class(ui::PRESSABLE)
                .h(px(34.0))
                .px(px(14.0))
                .items_center()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(ui::WORKSPACE_BORDER)
                .bg(ui::LIBRARY_SURFACE)
                .on_press(move || cancel.edit(|w| w.request(Destination::Registry(Page::Library))))
                .child(
                    text("Cancel")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM),
                ),
        )
        .child(
            nsh_base::button()
                .app_class(ui::PRESSABLE)
                .h(px(34.0))
                .px(px(14.0))
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .rounded_md()
                .border_1()
                .border_color(ui::WORKSPACE_BORDER)
                .bg(ui::LIBRARY_SURFACE)
                .text_color(ui::STDIO_FOREGROUND)
                .on_press(move || {
                    let parsed = {
                        let workspace = inspect_ui.workspace.borrow();
                        workspace.registry.draft.as_ref().map(|draft| {
                            let name = if draft.name.trim().is_empty() {
                                "Unnamed server".to_owned()
                            } else {
                                draft.name.trim().to_owned()
                            };
                            (name, draft.server())
                        })
                    };
                    if let Some((name, result)) = parsed {
                        match result {
                            Ok(server) => mcp_inspector::open(
                                &inspect_ui,
                                mcp_inspector::Origin::Server(server_id.clone()),
                                server_id.clone(),
                                name,
                                server,
                            ),
                            Err(err) => inspect_ui.edit(|w| {
                                w.registry.probe_seq += 1;
                                w.registry.probe = Some(ProbeState {
                                    run_id: w.registry.probe_seq,
                                    server_name: name,
                                    running: false,
                                    outcome: Some(probe::ProbeOutcome::failed(
                                        err,
                                        std::time::Duration::ZERO,
                                    )),
                                });
                            }),
                        }
                    }
                })
                .child(ui::inspect_icon(14.0))
                .child(
                    text("Inspect")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .child(
            nsh_base::button()
                .app_class(ui::PRESSABLE)
                .disabled(checking)
                .h(px(34.0))
                .px(px(14.0))
                .items_center()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(ui::WORKSPACE_BORDER)
                .bg(ui::LIBRARY_SURFACE)
                .text_color(ui::STDIO_FOREGROUND)
                .on_press(move || {
                    let parsed = {
                        let workspace = check_ui.workspace.borrow();
                        workspace.registry.draft.as_ref().map(|draft| {
                            let name = if draft.name.trim().is_empty() {
                                "Unnamed server".to_owned()
                            } else {
                                draft.name.trim().to_owned()
                            };
                            (name, draft.server())
                        })
                    };
                    if let Some((name, result)) = parsed {
                        match result {
                            Ok(server) => start_probe(&check_ui, name, server),
                            Err(err) => check_ui.edit(|w| {
                                w.registry.probe_seq += 1;
                                w.registry.probe = Some(ProbeState {
                                    run_id: w.registry.probe_seq,
                                    server_name: name,
                                    running: false,
                                    outcome: Some(probe::ProbeOutcome::failed(
                                        err,
                                        std::time::Duration::ZERO,
                                    )),
                                });
                            }),
                        }
                    }
                })
                .child(
                    text(if checking { "Checking…" } else { "Check" })
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .child(
            nsh_base::button()
                .app_class(ui::PRESSABLE)
                .disabled(editor.stale || editor.snapshot.is_none())
                .h(px(34.0))
                .px(px(18.0))
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(ui::SAVE_SURFACE)
                .text_color(ui::SAVE_FOREGROUND)
                .on_press(move || {
                    save.edit(|w| {
                        w.registry.save_server();
                    })
                })
                .child(
                    text("Save")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        );

    view()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(scroll().flex_1().min_h_0().child(content))
        .child(footer)
}

fn navigate(ui: &Ui, page: Page) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || ui.edit(|w| w.request(Destination::Registry(page.clone())))
}

fn server_card(
    ui: &Ui,
    id: &str,
    server: &Server,
    presets: Vec<&str>,
    stale: bool,
) -> impl IntoElement + use<> {
    let name = label(server.name.as_deref(), "Unnamed server").to_owned();
    let description = server
        .description
        .as_deref()
        .unwrap_or("No description")
        .to_owned();
    let transport = server.connection.transport();
    let summary = server_summary(server);
    let meta = server_meta(server);
    let edit_nav = navigate(ui, Page::Server(id.to_owned()));
    let card_nav = navigate(ui, Page::Server(id.to_owned()));
    let inspect_ui = ui.clone();
    let inspect_id = id.to_owned();
    let inspect_name = name.clone();
    let inspect_server = server.clone();
    let check_ui = ui.clone();
    let check_name = name.clone();
    let check_server = server.clone();
    let delete_ui = ui.clone();
    let delete_id = id.to_owned();

    let mut footer = view().flex_row().flex_wrap().items_center().gap(px(6.0));
    if presets.is_empty() {
        footer = footer.child(
            text("Not in any preset")
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    } else {
        footer = footer.child(
            text("In presets")
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
        for preset_name in presets {
            footer = footer.child(
                view()
                    .px_2()
                    .py(px(2.0))
                    .rounded_md()
                    .bg(ui::PRESET_SURFACE)
                    .child(
                        text(preset_name.to_owned())
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ui::STDIO_FOREGROUND),
                    ),
            );
        }
    }
    footer = footer.child(view().flex_1());
    if let Some(meta) = meta {
        footer = footer.child(
            text(meta)
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    }

    let top_row = view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(
            nsh_base::button()
                .app_class(ui::PRESSABLE)
                .flex_1()
                .min_w_0()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .rounded_md()
                .on_press(card_nav)
                .child(ui::transport_tile(transport, 36.0, 18.0, true))
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            text(name.clone())
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        )
                        .child(
                            text(description)
                                .text_size(px(12.0))
                                .text_color(|| theme().muted_foreground)
                                .truncate(),
                        ),
                )
                .child(ui::transport_badge(transport, true)),
        )
        .child(ui::server_actions(
            &name,
            stale,
            edit_nav,
            move || {
                mcp_inspector::open(
                    &inspect_ui,
                    mcp_inspector::Origin::Library,
                    inspect_id.clone(),
                    inspect_name.clone(),
                    inspect_server.clone(),
                );
            },
            move || start_probe(&check_ui, check_name.clone(), check_server.clone()),
            move || {
                delete_ui.edit(|w| w.confirm_registry_delete(Delete::Server(delete_id.clone())));
            },
        ));

    view()
        .key(id.to_owned())
        .flex_1()
        .min_w_0()
        .p(px(14.0))
        .gap(px(10.0))
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(top_row)
        .child(
            view()
                .px(px(10.0))
                .py(px(7.0))
                .rounded_md()
                .bg(ui::WORKSPACE_SURFACE)
                .child(
                    text(summary)
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground)
                        .truncate(),
                ),
        )
        .child(footer)
}

pub(super) fn page(
    ui: &Ui,
    editor: &Editor,
    catalog: Option<&agent_env::skills_manager::Catalog>,
) -> impl IntoElement + use<> {
    if let (Page::Server(_), Some(form)) = (&editor.page, &editor.draft) {
        return server_page(ui, editor, form).into_element();
    }
    let mut body = view().px(px(28.0)).py_5().gap(px(14.0)).min_w_0();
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
        body = body.child(preset_page(ui, editor, id, form, catalog));
    } else if let Some(registry) = editor.registry() {
        body = body.child(ui::breadcrumb(ui, "Library", "MCP"));
        let total = registry.servers.len();
        let preset_count = registry.presets.len();
        let server_noun = if total == 1 { "server" } else { "servers" };
        let preset_noun = if preset_count == 1 {
            "preset"
        } else {
            "presets"
        };
        let add_http_ui = ui.clone();
        let add_stdio_ui = ui.clone();
        let header = view()
            .flex_row()
            .items_start()
            .gap_3()
            .child(
                view()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        text("MCP Library")
                            .text_size(px(24.0))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text(format!(
                            "{total} {server_noun} · {preset_count} {preset_noun} · shared by every project on this machine"
                        ))
                        .text_size(px(13.0))
                        .text_color(|| theme().muted_foreground),
                    ),
            )
            .child(
                nsh_base::button()
                    .app_class(ui::PRESSABLE)
                    .h(px(34.0))
                    .px(px(14.0))
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .rounded_md()
                    .border_1()
                    .border_color(ui::WORKSPACE_BORDER)
                    .bg(ui::LIBRARY_SURFACE)
                    .on_press(move || add_http_ui.edit(|w| w.registry.add_server(Transport::Http)))
                    .child(ui::transport_svg(Transport::Http, 14.0))
                    .child(
                        text("Add HTTP server")
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM),
                    ),
            )
            .child(
                nsh_base::button()
                    .app_class(ui::PRESSABLE)
                    .h(px(34.0))
                    .px(px(14.0))
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .rounded_md()
                    .bg(ui::SAVE_SURFACE)
                    .text_color(ui::SAVE_FOREGROUND)
                    .on_press(move || {
                        add_stdio_ui.edit(|w| w.registry.add_server(Transport::Stdio))
                    })
                    .child(ui::transport_svg(Transport::Stdio, 14.0))
                    .child(
                        text("Add stdio server")
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            );
        body = body.child(header);
        if let Some(probe_state) = &editor.probe {
            body = body.child(probe_banner(probe_state, None, None));
        }

        let stdio_count = registry
            .servers
            .values()
            .filter(|s| s.connection.transport() == Transport::Stdio)
            .count();
        let http_count = total - stdio_count;
        let filter = ui.registry_filter;
        let search_box = view()
            .flex_1()
            .max_w(px(280.0))
            .h(px(34.0))
            .px(px(10.0))
            .flex_row()
            .items_center()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(ui::WORKSPACE_BORDER)
            .bg(ui::LIBRARY_SURFACE)
            .child(ui::search_icon())
            .child(
                nsh_base::input()
                    .flex_1()
                    .min_w_0()
                    .label("Search servers")
                    .placeholder("Search servers")
                    .bg(AdaptiveColor::TRANSPARENT)
                    .text_size(px(13.0))
                    .value(move || filter.get().query)
                    .on_change(move |q: &str| {
                        filter.update(|f| f.query = q.to_owned());
                    }),
            );

        let chips = dynamic(move || {
            let current = filter.get().transport;
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(ui::filter_chip(
                    format!("All · {total}"),
                    current.is_none(),
                    move || filter.update(|f| f.transport = None),
                ))
                .child(ui::filter_chip(
                    format!("Stdio · {stdio_count}"),
                    current == Some(Transport::Stdio),
                    move || filter.update(|f| f.transport = Some(Transport::Stdio)),
                ))
                .child(ui::filter_chip(
                    format!("HTTP · {http_count}"),
                    current == Some(Transport::Http),
                    move || filter.update(|f| f.transport = Some(Transport::Http)),
                ))
        });

        body = body.child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(search_box)
                .child(chips),
        );

        let mut servers: Vec<(String, Server, Vec<String>)> = registry
            .servers
            .iter()
            .map(|(id, server)| {
                let presets = preset_names_for(registry, id)
                    .into_iter()
                    .map(str::to_owned)
                    .collect();
                (id.clone(), server.clone(), presets)
            })
            .collect();
        servers.sort_by(|a, b| a.1.name.as_deref().cmp(&b.1.name.as_deref()));

        let stale = editor.stale;
        let card_ui = ui.clone();
        body = body.child(dynamic(move || {
            let current = filter.get();
            let query = current.query.trim().to_lowercase();
            let matching: Vec<_> = servers
                .iter()
                .filter(|(_, server, _)| {
                    current
                        .transport
                        .is_none_or(|t| server.connection.transport() == t)
                        && (query.is_empty()
                            || label(server.name.as_deref(), "Unnamed server")
                                .to_lowercase()
                                .contains(&query)
                            || server
                                .description
                                .as_deref()
                                .is_some_and(|d| d.to_lowercase().contains(&query))
                            || server_summary(server).to_lowercase().contains(&query))
                })
                .collect();
            let mut grid = view().gap_3();
            if servers.is_empty() {
                return grid.child(
                    text("No MCP servers yet")
                        .text_sm()
                        .text_color(|| theme().muted_foreground),
                );
            }
            if matching.is_empty() {
                return grid.child(
                    text("No matching MCP servers.")
                        .text_sm()
                        .text_color(|| theme().muted_foreground),
                );
            }
            for pair in matching.chunks(2) {
                let mut row = view().flex_row().gap_3();
                for (id, server, presets) in pair {
                    let preset_refs: Vec<&str> = presets.iter().map(String::as_str).collect();
                    row = row.child(server_card(&card_ui, id, server, preset_refs, stale));
                }
                if pair.len() == 1 {
                    row = row.child(view().flex_1().min_w_0());
                }
                grid = grid.child(row);
            }
            grid
        }));
    } else {
        body = body.child(ui::breadcrumb(ui, "Library", "MCP")).child(
            text("MCP Library")
                .text_size(px(24.0))
                .font_weight(FontWeight::SEMIBOLD),
        );
    }
    scroll().flex_1().child(body).into_element()
}

fn preset_page(
    ui: &Ui,
    editor: &Editor,
    id: &str,
    form: &PresetForm,
    catalog: Option<&agent_env::skills_manager::Catalog>,
) -> impl IntoElement + use<> {
    let editable = !editor.stale && editor.snapshot.is_some();
    let name_ui = ui.clone();
    let description_ui = ui.clone();
    let header = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(ui::preset_header_tile())
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(ui::inline_header_input(
                    "Name",
                    form.name.clone(),
                    "Preset name",
                    true,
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
                .child(ui::inline_header_input(
                    "Description",
                    form.description.clone(),
                    "Add a description",
                    false,
                    move |value| {
                        description_ui.edit_registry_text(|editor| {
                            if let Some(form) = &mut editor.preset_draft {
                                form.description = value.to_owned();
                            }
                        });
                    },
                    blur_fields(ui),
                    commit_preset_fields(ui),
                )),
        );

    let (enabled_count, total_count) = editor
        .registry()
        .and_then(|registry| {
            let preset = registry.presets.get(id)?;
            let enabled = registry
                .servers
                .keys()
                .filter(|server_id| preset.members.contains(*server_id))
                .count();
            Some((enabled, registry.servers.len()))
        })
        .unwrap_or((0, 0));

    let mut members_card = view()
        .rounded_lg()
        .border_1()
        .border_color(ui::WORKSPACE_BORDER)
        .bg(ui::LIBRARY_SURFACE)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px_4()
                .py(px(14.0))
                .border_b_1()
                .border_color(ui::CARD_DIVIDER)
                .child(
                    text("Members")
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    view()
                        .px_2()
                        .py(px(2.0))
                        .rounded_full()
                        .bg(ui::STDIO_SURFACE)
                        .child(
                            text(format!("{enabled_count} of {total_count} enabled"))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ui::STDIO_FOREGROUND),
                        ),
                )
                .child(view().flex_1())
                .child(
                    text("Enabled")
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                ),
        );

    if let Some(registry) = editor.registry()
        && let Some(preset) = registry.presets.get(id)
    {
        if registry.servers.is_empty() {
            members_card = members_card.child(
                view().p_4().child(
                    text("Add a server in MCP Library to include it in this preset.")
                        .text_sm()
                        .text_color(|| theme().muted_foreground),
                ),
            );
        }
        let mut servers: Vec<_> = registry.servers.iter().collect();
        servers.sort_by_key(|(_, server)| server.name.as_deref());
        let len = servers.len();
        for (idx, (server_id, server)) in servers.into_iter().enumerate() {
            let name = label(server.name.as_deref(), "Unnamed server");
            let enabled = preset.members.contains(server_id);
            let transport = server.connection.transport();
            let event_ui = ui.clone();
            let preset_id = id.to_owned();
            let item_id = server_id.clone();
            let mut row = view()
                .flex_row()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .bg(if enabled {
                    ui::ROW_ENABLED_SURFACE
                } else {
                    ui::LIBRARY_SURFACE
                })
                .when(idx + 1 < len, |r| {
                    r.border_b_1().border_color(ui::CARD_DIVIDER)
                })
                .child(ui::transport_tile(transport, 32.0, 16.0, enabled))
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            text(name.to_owned())
                                .text_size(px(13.5))
                                .font_weight(if enabled {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .when(!enabled, |t| t.text_color(|| theme().muted_foreground))
                                .truncate(),
                        )
                        .child(
                            text(server_summary(server))
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground)
                                .truncate(),
                        ),
                )
                .child(ui::transport_badge(transport, enabled));
            row = if editable {
                row.child(ui::enable_switch(
                    "preset-member",
                    format!("Enable {name}"),
                    enabled,
                    move |value| {
                        event_ui.edit(|w| w.registry.set_member(&preset_id, &item_id, *value));
                    },
                ))
            } else {
                row.child(text(if enabled { "Enabled" } else { "Disabled" }).text_sm())
            };
            members_card = members_card.child(row);
            if let Some((key, message)) = &editor.member_error
                && key == server_id
            {
                members_card = members_card.child(
                    view()
                        .px_4()
                        .py_2()
                        .child(text(message.clone()).role(AccessibilityRole::Alert)),
                );
            }
        }
    }

    let saved_name = editor
        .registry()
        .and_then(|r| r.presets.get(id))
        .and_then(|p| p.name.as_deref());
    let paired_skill_preset = saved_name
        .and_then(|name| catalog.and_then(|cat| cat.find_preset(name).map(|_| (cat, name))));

    let breadcrumb_name = if form.name.trim().is_empty() {
        "Unnamed preset".to_owned()
    } else {
        form.name.clone()
    };
    let mut out = view()
        .gap(px(14.0))
        .child(ui::breadcrumb(ui, "Presets", breadcrumb_name))
        .child(header)
        .child(members_card);
    if let Some((cat, preset_name)) = paired_skill_preset {
        out = out.child(super::skills::read_only_skills_card(
            ui,
            cat,
            preset_name,
            super::skills::Origin::McpPreset(id.to_owned()),
        ));
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SidebarPreset {
    Combined { name: String, mcp_id: String },
    SkillOnly { name: String },
    McpOnly { name: String, mcp_id: String },
}

impl SidebarPreset {
    pub fn display_name(&self) -> &str {
        match self {
            Self::Combined { name, .. } | Self::SkillOnly { name } | Self::McpOnly { name, .. } => {
                name
            }
        }
    }
}

pub(super) fn unified_presets(
    catalog: Option<&agent_env::skills_manager::Catalog>,
    registry: Option<&Registry>,
) -> Vec<SidebarPreset> {
    let mut matched_skill_presets = std::collections::BTreeSet::new();
    let mut entries = Vec::new();
    if let Some(registry) = registry {
        for (id, preset) in &registry.presets {
            let name = label(preset.name.as_deref(), "Unnamed preset").to_owned();
            let has_skill_pair = preset
                .name
                .as_deref()
                .is_some_and(|exact| catalog.is_some_and(|cat| cat.find_preset(exact).is_some()));
            if has_skill_pair && matched_skill_presets.insert(name.clone()) {
                entries.push(SidebarPreset::Combined {
                    name,
                    mcp_id: id.clone(),
                });
            } else {
                entries.push(SidebarPreset::McpOnly {
                    name,
                    mcp_id: id.clone(),
                });
            }
        }
    }
    if let Some(catalog) = catalog {
        for preset in &catalog.presets {
            if !matched_skill_presets.contains(&preset.name) {
                entries.push(SidebarPreset::SkillOnly {
                    name: preset.name.clone(),
                });
            }
        }
    }
    entries.sort_by(|a, b| a.display_name().cmp(b.display_name()));
    entries
}

pub(super) fn preset_list(
    ui: &Ui,
    entries: &[SidebarPreset],
    editor: &Editor,
    registry_active: bool,
    skills: &super::skills::Viewer,
    skills_active: bool,
    has_skills_catalog: bool,
) -> impl IntoElement + use<> {
    let mut list = view().gap(px(2.));
    for entry in entries {
        let name = entry.display_name().to_owned();
        let (selected, badge, destination, delete_id) = match entry {
            SidebarPreset::Combined { mcp_id, .. } => {
                let active = (registry_active
                    && matches!(&editor.page, Page::Preset(active) if active == mcp_id))
                    || (skills_active
                        && matches!(
                            &skills.page,
                            super::skills::Page::Skill {
                                origin: super::skills::Origin::McpPreset(active),
                                ..
                            } if active == mcp_id
                        ));
                (
                    active,
                    Some("S+M"),
                    Destination::Registry(Page::Preset(mcp_id.clone())),
                    Some(mcp_id.clone()),
                )
            }
            SidebarPreset::SkillOnly { name } => {
                let active = skills_active
                    && matches!(
                        &skills.page,
                        super::skills::Page::Preset(active)
                            | super::skills::Page::Skill {
                                origin: super::skills::Origin::SkillPreset(active),
                                ..
                            } if active == name
                    );
                (
                    active,
                    Some("S"),
                    Destination::Skills(super::skills::Page::Preset(name.clone())),
                    None,
                )
            }
            SidebarPreset::McpOnly { mcp_id, .. } => {
                let active = registry_active
                    && matches!(&editor.page, Page::Preset(active) if active == mcp_id);
                (
                    active,
                    has_skills_catalog.then_some("M"),
                    Destination::Registry(Page::Preset(mcp_id.clone())),
                    Some(mcp_id.clone()),
                )
            }
        };

        let open_ui = ui.clone();
        let mut row_button = nsh_base::button()
            .app_class(ui::SIDEBAR_PRESSABLE)
            .flex_1()
            .min_w_0()
            .h_8()
            .flex_row()
            .items_center()
            .gap_2()
            .pl(px(6.))
            .pr_1()
            .rounded_md()
            .text_color(ui::SIDEBAR_FOREGROUND)
            .selected(selected)
            .on_press(move || open_ui.edit(|w| w.request(destination.clone())))
            .child(ui::sidebar_indicator(selected))
            .child(
                text(name.clone())
                    .flex_1()
                    .truncate()
                    .text_size(px(13.5))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    }),
            );
        if let Some(tag) = badge {
            row_button = row_button.child(
                text(tag)
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ui::SIDEBAR_SECONDARY),
            );
        }

        let mut row = view()
            .group()
            .flex_row()
            .items_center()
            .h_8()
            .pr_1()
            .rounded_md()
            .bg(if selected {
                ui::SELECTED_PROJECT
            } else {
                ui::SIDEBAR_SURFACE
            })
            .hover(move |style| {
                style.bg(if selected {
                    ui::SELECTED_PROJECT
                } else {
                    ui::SIDEBAR_HOVER
                })
            })
            .child(row_button);

        if let Some(id_to_remove) = delete_id {
            let remove = ui.clone();
            row = row.child(ui::preset_trash(name, move || {
                remove.edit(|w| w.confirm_registry_delete(Delete::Preset(id_to_remove.clone())));
            }));
        }

        list = list.child(row);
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

    #[test]
    fn unified_presets_merge_same_name_and_prompt_on_dirty_draft_to_skills() {
        use agent_env::skills_manager::{Catalog, PresetInfo};

        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("mcp.toml");
        let mut editor = Editor::with_path(Ok(path.clone()));
        assert!(editor.add_preset());
        let Page::Preset(mcp_shared_id) = editor.page.clone() else {
            panic!("expected preset page");
        };
        editor.preset_draft.as_mut().unwrap().name = "Research".into();
        editor.commit_preset_fields();

        assert!(editor.add_preset());
        let Page::Preset(mcp_only_id) = editor.page.clone() else {
            panic!("expected second preset page");
        };
        editor.preset_draft.as_mut().unwrap().name = "Alpha MCP".into();
        editor.commit_preset_fields();

        let catalog = Catalog {
            presets: vec![
                PresetInfo {
                    id: "p1".into(),
                    name: "Research".into(),
                    description: Some("Skill research".into()),
                    icon: None,
                    sort_order: 0,
                    skill_count: 1,
                    active: true,
                },
                PresetInfo {
                    id: "p2".into(),
                    name: "Writing".into(),
                    description: None,
                    icon: None,
                    sort_order: 1,
                    skill_count: 0,
                    active: true,
                },
            ],
            ..Catalog::default()
        };

        let entries = unified_presets(Some(&catalog), editor.registry());
        assert_eq!(
            entries,
            vec![
                SidebarPreset::McpOnly {
                    name: "Alpha MCP".into(),
                    mcp_id: mcp_only_id,
                },
                SidebarPreset::Combined {
                    name: "Research".into(),
                    mcp_id: mcp_shared_id.clone(),
                },
                SidebarPreset::SkillOnly {
                    name: "Writing".into(),
                },
            ]
        );

        // Deleting the MCP side leaves the Skills Manager preset as SkillOnly.
        editor.delete(Delete::Preset(mcp_shared_id));
        let entries_after = unified_presets(Some(&catalog), editor.registry());
        assert!(entries_after.contains(&SidebarPreset::SkillOnly {
            name: "Research".into(),
        }));

        // Unsaved MCP server edits prompt before navigating to Skill Library.
        let mut workspace = Workspace {
            registry: editor,
            skills: super::super::skills::Viewer::with_catalog(Ok(catalog)),
            ..Workspace::default()
        };
        workspace.request(Destination::Registry(Page::Library));
        workspace.registry.add_server(Transport::Stdio);
        workspace.registry.draft.as_mut().unwrap().name = "Unsaved".into();
        workspace.request(Destination::Skills(super::super::skills::Page::Library));
        assert!(matches!(
            workspace.registry_prompt.take(),
            Some(RegistryPrompt::Discard(Destination::Skills(
                super::super::skills::Page::Library
            )))
        ));
        assert!(!workspace.skills_active);
    }
}
