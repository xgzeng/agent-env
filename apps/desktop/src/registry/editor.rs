//! Per-user MCP registry editor state, form drafts, and persistence.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agent_env::mcp::commands;
use agent_env::mcp::registry::{
    Connection, Preset, Registry, Server, Transport,
    editor::{Edit, SaveOutcome, Snapshot},
};

use super::probe::ProbeState;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Filter {
    pub(super) query: String,
    pub(super) transport: Option<Transport>,
}

#[derive(Clone)]
pub(crate) enum Page {
    Library,
    Server(String),
    Preset(String),
}

#[derive(Clone)]
pub(crate) enum Delete {
    Server(String),
    Preset(String),
}

pub(crate) struct Editor {
    path: Result<PathBuf, String>,
    pub(crate) page: Page,
    pub(super) snapshot: Option<Snapshot>,
    pub(super) error: Option<String>,
    pub(super) stale: bool,
    pub(super) draft: Option<ServerForm>,
    pub(super) preset_draft: Option<PresetForm>,
    pub(super) member_error: Option<(String, String)>,
    pub(super) probe: Option<ProbeState>,
    pub(super) probe_seq: u64,
}

#[derive(Clone, PartialEq)]
pub(super) struct PresetForm {
    pub(super) name: String,
    pub(super) description: String,
}

impl From<&Preset> for PresetForm {
    fn from(preset: &Preset) -> Self {
        Self {
            name: preset.name.clone().unwrap_or_default(),
            description: preset.description.clone().unwrap_or_default(),
        }
    }
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct ServerForm {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) transport: Transport,
    pub(super) command_line: String,
    pub(super) env: Vec<(String, String)>,
    pub(super) endpoint: String,
    pub(super) bearer: String,
    pub(super) headers: Vec<(String, String)>,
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

pub(super) fn mapping_complete(row: &(String, String)) -> bool {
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
    pub(super) fn mapping_rows_mut(&mut self, http: bool) -> &mut Vec<(String, String)> {
        if http {
            &mut self.headers
        } else {
            &mut self.env
        }
    }

    pub(super) fn update_mapping(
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

    pub(super) fn add_mapping(&mut self, http: bool) -> bool {
        let rows = self.mapping_rows_mut(http);
        if !rows.last().is_some_and(mapping_complete) {
            return false;
        }
        rows.push(Default::default());
        true
    }

    pub(super) fn server(&self) -> Result<Server, String> {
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

impl Default for Editor {
    fn default() -> Self {
        Self::with_path(commands::registry_path().map_err(|e| format!("{e:#}")))
    }
}

impl Editor {
    pub(crate) fn with_path(path: Result<PathBuf, String>) -> Self {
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

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn reload(&mut self) {
        let had_error = self.stale;
        match self
            .path
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|path| Snapshot::read(path).map_err(|error| format!("{error:#}")))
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

    pub(crate) fn registry(&self) -> Option<&Registry> {
        self.snapshot.as_ref().map(Snapshot::registry)
    }

    pub(crate) fn dirty(&self) -> bool {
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

    pub(crate) fn open(&mut self, page: Page) {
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
            Ok(SaveOutcome::Saved { snapshot, created }) => {
                self.snapshot = Some(snapshot);
                Ok(created)
            }
            Ok(SaveOutcome::Stale) => {
                self.stale = true;
                Err("MCP registry changed on disk. Reload and review your changes.".into())
            }
            Ok(SaveOutcome::Rejected(message)) => Err(message),
            Err(error) => Err(format!("{error:#}")),
        }
    }

    /// Persist valid metadata edits for the active preset.
    pub(crate) fn commit_preset_fields(&mut self) {
        if !self.stale && matches!(self.page, Page::Preset(_)) && self.dirty() {
            self.save_preset();
        }
    }

    pub(crate) fn save_server(&mut self) -> bool {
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

    pub(crate) fn add_server(&mut self, transport: Transport) {
        match self.save(Edit::AddServer(transport)) {
            Ok(Some(id)) => self.open(Page::Server(id)),
            Ok(None) => (),
            Err(error) => self.error = Some(error),
        }
    }

    pub(crate) fn add_preset(&mut self) -> bool {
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

    pub(super) fn set_member(&mut self, preset: &str, server: &str, enabled: bool) {
        self.member_error = self
            .save(Edit::Member {
                preset,
                server,
                enabled,
            })
            .err()
            .map(|message| (server.to_owned(), message));
    }

    pub(crate) fn delete_message(&self, item: &Delete) -> Option<String> {
        let registry = self.registry()?;
        let name = match item {
            Delete::Server(id) => registry.servers.get(id)?.display_name("Unnamed server"),
            Delete::Preset(id) => registry.presets.get(id)?.display_name("Unnamed preset"),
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

    pub(crate) fn delete(&mut self, item: Delete) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::{SidebarPreset, unified_presets};
    use crate::{Destination, RegistryPrompt, Workspace};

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
        let mut editor = Editor::with_path(Ok(path));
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
            skills: crate::skills::Viewer::with_catalog(Ok(catalog)),
            ..Workspace::default()
        };
        workspace.request(Destination::Registry(Page::Library));
        workspace.registry.add_server(Transport::Stdio);
        workspace.registry.draft.as_mut().unwrap().name = "Unsaved".into();
        workspace.request(Destination::Skills(crate::skills::Page::Library));
        assert!(matches!(
            workspace.registry_prompt.take(),
            Some(RegistryPrompt::Discard(Destination::Skills(
                crate::skills::Page::Library
            )))
        ));
        assert!(!workspace.is_skills());
    }
}
