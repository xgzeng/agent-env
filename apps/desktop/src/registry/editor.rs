//! Per-user MCP registry editor state, form drafts, and persistence.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agent_env::mcp::{Connection, McpServer, McpTransportType};
use agent_env::preset::Preset;
use agent_env::registry::ImportedPreset;
use agent_env::registry::{
    Registry,
    editor::{Edit, ImportConflict, PresetMember, SaveOutcome, Snapshot},
};

use super::probe::ProbeState;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Filter {
    pub(super) query: String,
    pub(super) transport: Option<McpTransportType>,
}

#[derive(Clone)]
pub(crate) enum Page {
    Library,
    Server(String),
}

#[derive(Clone)]
pub(crate) enum Delete {
    Server(String),
    Preset(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Deletion {
    pub(crate) name: String,
    pub(crate) discards_draft: bool,
    pub(crate) references: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ImportSummary {
    pub created: usize,
    pub merged: usize,
    pub skipped: usize,
}

impl ImportSummary {
    pub(crate) fn message(self) -> String {
        let mut parts = Vec::new();
        if self.created > 0 {
            let noun = if self.created == 1 {
                "preset"
            } else {
                "presets"
            };
            parts.push(format!("Imported {} {noun}", self.created));
        }
        if self.merged > 0 {
            let noun = if self.merged == 1 {
                "preset"
            } else {
                "presets"
            };
            parts.push(format!(
                "merged skills into {} existing {noun}",
                self.merged
            ));
        }
        if parts.is_empty() {
            "No preset changes were needed.".to_owned()
        } else {
            let mut text = parts.join(" and ");
            if self.skipped > 0 {
                text.push_str(&format!(" ({} skipped)", self.skipped));
            }
            text.push('.');
            text
        }
    }
}

pub(crate) struct Editor {
    path: Result<PathBuf, String>,
    pub(crate) page: Page,
    pub(super) snapshot: Option<Snapshot>,
    pub(super) error: Option<String>,
    pub(crate) stale: bool,
    pub(super) draft: Option<ServerForm>,
    pub(crate) preset_draft: Option<(String, PresetForm)>,
    pub(crate) member_error: Option<(String, String)>,
    pub(super) probe: Option<ProbeState>,
    pub(super) probe_seq: u64,
}

#[derive(Clone, PartialEq)]
pub(crate) struct PresetForm {
    pub(crate) name: String,
    pub(crate) description: String,
}

impl From<&Preset> for PresetForm {
    fn from(preset: &Preset) -> Self {
        Self {
            name: preset.name.clone(),
            description: preset.description.clone().unwrap_or_default(),
        }
    }
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct ServerForm {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) transport: McpTransportType,
    pub(super) command_line: String,
    pub(super) env: Vec<(String, String)>,
    pub(super) endpoint: String,
    pub(super) bearer: String,
    pub(super) headers: Vec<(String, String)>,
}

impl From<&McpServer> for ServerForm {
    fn from(server: &McpServer) -> Self {
        let mut form = Self {
            name: server.name.clone(),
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
        form.mapping_rows_mut(form.transport == McpTransportType::Http)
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

    pub(super) fn server(&self) -> Result<McpServer, String> {
        let connection = if self.transport == McpTransportType::Http {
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
        Ok(McpServer {
            name: self.name.trim().to_owned(),
            description: optional(&self.description),
            connection,
        })
    }
}

impl Default for Editor {
    fn default() -> Self {
        Self::with_path(agent_env::registry::default_dir().map_err(|e| format!("{e:#}")))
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
                let server_removed = matches!(
                    &self.page,
                    Page::Server(id) if !snapshot.registry().mcp_servers.contains_key(id)
                );
                let preset_removed = self
                    .preset_draft
                    .as_ref()
                    .is_some_and(|(id, _)| !snapshot.registry().presets.contains_key(id));
                let removed = server_removed || preset_removed;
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

    pub(crate) fn preset_form(&self, id: &str) -> Option<&PresetForm> {
        self.preset_draft
            .as_ref()
            .filter(|(active, _)| active == id)
            .map(|(_, form)| form)
    }

    pub(crate) fn preset_dirty(&self) -> bool {
        let Some((id, draft)) = &self.preset_draft else {
            return false;
        };
        self.registry()
            .and_then(|registry| registry.presets.get(id))
            .is_none_or(|preset| *draft != PresetForm::from(preset))
    }

    pub(crate) fn dirty(&self) -> bool {
        if self.preset_dirty() {
            return true;
        }
        self.draft.as_ref().is_some_and(|draft| match &self.page {
            Page::Server(id) => self
                .registry()
                .and_then(|registry| registry.mcp_servers.get(id))
                .is_none_or(|server| draft.server().as_ref() != Ok(server)),
            Page::Library => *draft != ServerForm::default(),
        })
    }

    pub(crate) fn open(&mut self, page: Page) {
        self.preset_draft = None;
        self.member_error = None;
        self.draft = match &page {
            Page::Library => None,
            Page::Server(id) => self
                .registry()
                .and_then(|registry| registry.mcp_servers.get(id))
                .map(ServerForm::from),
        };
        self.page = page;
        self.probe = None;
        if self.snapshot.is_some() && !self.stale {
            self.error = None;
        }
    }

    pub(crate) fn open_preset(&mut self, id: &str) {
        self.draft = None;
        self.page = Page::Library;
        self.member_error = None;
        self.probe = None;
        self.preset_draft = self
            .registry()
            .and_then(|registry| registry.presets.get(id))
            .map(|preset| (id.to_owned(), PresetForm::from(preset)));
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

    /// Persist valid metadata edits for the active preset, returning the updated preset key when renamed.
    pub(crate) fn commit_preset_fields(&mut self) -> Option<String> {
        if !self.stale && self.preset_dirty() {
            self.save_preset()
        } else {
            None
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

    pub(crate) fn add_server(&mut self, transport: McpTransportType) {
        match self.save(Edit::AddServer(transport)) {
            Ok(Some(id)) => self.open(Page::Server(id)),
            Ok(None) => (),
            Err(error) => self.error = Some(error),
        }
    }

    pub(crate) fn add_preset(&mut self) -> Option<String> {
        match self.save(Edit::AddPreset) {
            Ok(Some(id)) => {
                self.open_preset(&id);
                Some(id)
            }
            Ok(None) => None,
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    pub(crate) fn import_presets(
        &mut self,
        presets: &[ImportedPreset],
        conflict: ImportConflict,
    ) -> Result<ImportSummary, String> {
        let Some(registry) = self.registry() else {
            return Err("Reload the registry before importing presets.".into());
        };
        let mut summary = ImportSummary::default();
        let mut batch_new = BTreeSet::new();
        for item in presets {
            let name = item.name.trim();
            if name.is_empty() {
                continue;
            }
            if let Some((_, existing)) = registry.find_preset(name) {
                if conflict == ImportConflict::MergeSkills {
                    let has_new_skills = item.skills.iter().any(|s| !existing.skills.contains(s));
                    let fills_description = existing.description.is_none()
                        && item
                            .description
                            .as_deref()
                            .is_some_and(|d| !d.trim().is_empty());
                    if has_new_skills || fills_description {
                        summary.merged += 1;
                    } else {
                        summary.skipped += 1;
                    }
                } else {
                    summary.skipped += 1;
                }
            } else if batch_new.insert(name.to_owned()) {
                summary.created += 1;
            }
        }
        self.save(Edit::ImportPresets { presets, conflict })?;
        self.error = None;
        Ok(summary)
    }

    fn save_preset(&mut self) -> Option<String> {
        let (id, form) = self.preset_draft.clone()?;
        let new_name = form.name.trim().to_owned();
        match self.save(Edit::PresetDetails {
            id: &id,
            name: form.name,
            description: optional(&form.description),
        }) {
            Ok(_) => {
                let active_key = if self
                    .registry()
                    .is_some_and(|registry| registry.presets.contains_key(&new_name))
                {
                    new_name
                } else {
                    id.clone()
                };
                self.preset_draft = self
                    .registry()
                    .and_then(|registry| registry.presets.get(&active_key))
                    .map(|preset| (active_key.clone(), PresetForm::from(preset)));
                self.error = None;
                (active_key != id).then_some(active_key)
            }
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    pub(crate) fn set_preset_member(
        &mut self,
        preset: &str,
        member: PresetMember<'_>,
        enabled: bool,
    ) {
        let error_key = match member {
            PresetMember::Skill(name) => format!("skill:{name}"),
            PresetMember::Mcp(id) => format!("mcp:{id}"),
        };
        self.member_error = self
            .save(Edit::PresetMember {
                preset,
                member,
                enabled,
            })
            .err()
            .map(|message| (error_key, message));
    }

    pub(crate) fn deletion(&self, item: &Delete) -> Option<Deletion> {
        let registry = self.registry()?;
        let mut references = Vec::new();
        let (name, active) = match item {
            Delete::Server(id) => {
                references.extend(
                    registry
                        .presets
                        .iter()
                        .filter(|(_, preset)| preset.mcps.contains(id))
                        .map(|(key, preset)| (key.clone(), preset.name.clone())),
                );
                references.sort_by(|a, b| a.1.cmp(&b.1));
                (
                    &registry.mcp_servers.get(id)?.name,
                    matches!(&self.page, Page::Server(active) if active == id),
                )
            }
            Delete::Preset(id) => (
                &registry.presets.get(id)?.name,
                self.preset_form(id).is_some(),
            ),
        };
        Some(Deletion {
            name: name.clone(),
            discards_draft: active && self.dirty(),
            references,
        })
    }

    pub(crate) fn delete(&mut self, item: &Delete) -> bool {
        let (edit, selected) = match item {
            Delete::Server(id) => (
                Edit::DeleteServer(id),
                matches!(&self.page, Page::Server(active) if active == id),
            ),
            Delete::Preset(id) => (Edit::DeletePreset(id), self.preset_form(id).is_some()),
        };
        match self.save(edit) {
            Ok(_) => {
                self.error = None;
                if selected {
                    self.open(Page::Library);
                }
                true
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
    use crate::{Destination, RegistryPrompt, Workspace};

    #[test]
    fn server_deletion_rechecks_membership_changed_on_disk() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("registry");
        let mut editor = Editor::with_path(Ok(dir.clone()));
        editor.add_server(McpTransportType::Stdio);
        let target = Delete::Server("new-server".into());
        assert!(editor.deletion(&target).unwrap().references.is_empty());
        let mut other = Editor::with_path(Ok(dir.clone()));
        let preset = other.add_preset().unwrap();
        other.set_preset_member(&preset, PresetMember::Mcp("new-server"), true);
        assert!(other.member_error.is_none());
        let server = agent_env::registry::server_path(&dir, "new-server");
        let before = std::fs::read(&server).unwrap();
        assert!(!editor.delete(&target));
        assert!(editor.stale);
        editor.reload();
        let preview = editor.deletion(&target).unwrap();
        assert_eq!(preview.references, [(preset.clone(), preset)]);
        assert!(!editor.delete(&target));
        assert_eq!(std::fs::read(server).unwrap(), before);
    }

    #[test]
    fn deleting_another_preset_keeps_the_current_draft() {
        let home = tempfile::tempdir().unwrap();
        let mut editor = Editor::with_path(Ok(home.path().join("registry")));
        let other = editor.add_preset().unwrap();
        let active = editor.add_preset().unwrap();
        editor.preset_draft.as_mut().unwrap().1.name = "Uncommitted".into();
        let target = Delete::Preset(other.clone());
        let preview = editor.deletion(&target).unwrap();
        assert_eq!(preview.name, other);
        assert!(!preview.discards_draft);
        assert!(editor.delete(&target));
        assert!(!editor.registry().unwrap().presets.contains_key(&other));
        assert_eq!(editor.preset_form(&active).unwrap().name, "Uncommitted");
        let target = Delete::Preset(active.clone());
        let preview = editor.deletion(&target).unwrap();
        assert_eq!(preview.name, active);
        assert!(preview.discards_draft);
        assert!(editor.delete(&target));
        assert!(editor.preset_draft.is_none());
    }

    #[test]
    fn add_preset_waits_for_dirty_draft_confirmation() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("agent-env");
        let mut workspace = Workspace {
            registry: Editor::with_path(Ok(dir.clone())),
            ..Workspace::default()
        };
        workspace.request(Destination::Registry(Page::Library));
        workspace.registry.add_server(McpTransportType::Stdio);
        let server_file = agent_env::registry::server_path(&dir, "new-server");
        let before = std::fs::read(&server_file).unwrap();
        workspace.registry.draft.as_mut().unwrap().name = "Unsaved server".into();
        workspace.request(Destination::AddPreset);
        assert!(matches!(
            workspace.registry_prompt.take(),
            Some(RegistryPrompt::Discard(_))
        ));
        assert_eq!(std::fs::read(&server_file).unwrap(), before);
        assert!(!agent_env::registry::presets_path(&dir).exists());
        assert_eq!(
            workspace.registry.draft.as_ref().unwrap().name,
            "Unsaved server"
        );
        workspace.request(Destination::AddPreset);
        let Some(RegistryPrompt::Discard(destination)) = workspace.registry_prompt.take() else {
            panic!("missing discard prompt");
        };
        workspace.navigate(destination);
        assert!(workspace.is_preset());
        assert_eq!(workspace.registry.registry().unwrap().presets.len(), 1);
    }

    #[test]
    fn registry_errors_keep_the_config_path_private() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("agent-env-secret-dir");
        std::fs::create_dir_all(&dir).unwrap();
        let presets = agent_env::registry::presets_path(&dir);
        std::fs::write(&presets, "malformed = [").unwrap();
        let mut editor = Editor::with_path(Ok(dir));
        let message = editor.error().unwrap();
        assert!(message.contains("malformed TOML"));
        assert!(!message.contains("agent-env-secret-dir"));
        assert!(!message.contains("presets.toml"));

        std::fs::remove_file(presets).unwrap();
        editor.reload();
        editor.add_server(McpTransportType::Http);
        editor.draft.as_mut().unwrap().endpoint = "invalid endpoint".into();
        editor.save_server();
        let message = editor.error().unwrap();
        assert!(message.contains("invalid HTTP endpoint"));
        assert!(!message.contains("agent-env-secret-dir"));
    }

    #[test]
    fn mapping_tables_require_an_explicit_add_before_saving() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("agent-env");
        let mut editor = Editor::with_path(Ok(dir.clone()));

        for (transport, destination) in [
            (McpTransportType::Stdio, "CHILD_TOKEN"),
            (McpTransportType::Http, "X-Token"),
        ] {
            let http = transport == McpTransportType::Http;
            editor.add_server(transport);
            let Page::Server(id) = editor.page.clone() else {
                panic!("expected the newly created server editor");
            };
            let server_file = agent_env::registry::server_path(&dir, &id);
            let before = std::fs::read(&server_file).unwrap();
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
            assert_eq!(std::fs::read(&server_file).unwrap(), before);

            editor.save_server();
            let saved = Snapshot::read(&dir).unwrap();
            let mappings = match &saved.registry().mcp_servers[&id].connection {
                Connection::Stdio { env, .. } => env,
                Connection::Http { header_env, .. } => header_env,
            };
            assert_eq!(mappings.len(), 1);
            assert_eq!(mappings[destination], "NEW_TOKEN");
        }
    }

    #[test]
    fn command_line_round_trips_literal_arguments() {
        let server = McpServer {
            name: "Search".into(),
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
        let dir = home.path().join("agent-env");
        let mut editor = Editor::with_path(Ok(dir.clone()));
        editor.add_server(McpTransportType::Stdio);
        let Page::Server(id) = editor.page.clone() else {
            panic!("expected the newly saved server editor");
        };
        assert_eq!(id, "new-server");
        let saved = Snapshot::read(&dir).unwrap();
        let server = &saved.registry().mcp_servers[&id];
        assert_eq!(server.name, "new-server");
        assert!(
            matches!(&server.connection, Connection::Stdio { command, .. } if command == "false")
        );
        assert!(!editor.dirty());

        editor.add_server(McpTransportType::Stdio);
        let Page::Server(second) = &editor.page else {
            panic!("expected the second saved server editor");
        };
        assert_ne!(&id, second);
        assert_eq!(
            editor.registry().unwrap().mcp_servers[second].name,
            "new-server-2"
        );
        editor.open(Page::Server(id.clone()));
        let first_file = agent_env::registry::server_path(&dir, &id);
        let saved = std::fs::read(&first_file).unwrap();
        editor.draft.as_mut().unwrap().name = "Discarded".into();
        editor.commit_preset_fields();
        assert_eq!(std::fs::read(&first_file).unwrap(), saved);
        editor.open(Page::Library);
        assert_eq!(std::fs::read(&first_file).unwrap(), saved);

        editor.open(Page::Server(id.clone()));
        editor.draft.as_mut().unwrap().name = "Research".into();
        editor.save_server();
        assert!(matches!(editor.page, Page::Library));
        assert!(!first_file.exists());
        assert!(agent_env::registry::server_path(&dir, "Research").is_file());
        let saved = Snapshot::read(&dir).unwrap();
        assert_eq!(saved.registry().mcp_servers.len(), 2);
        assert_eq!(saved.registry().mcp_servers["Research"].name, "Research");

        editor.add_server(McpTransportType::Http);
        let Page::Server(http) = editor.page.clone() else {
            panic!("expected the HTTP server editor");
        };
        let saved = Snapshot::read(&dir).unwrap();
        assert_eq!(
            saved.registry().mcp_servers[&http].connection.transport(),
            McpTransportType::Http
        );
        editor.draft.as_mut().unwrap().endpoint = "https://example.invalid/mcp".into();
        editor.save_server();
        assert!(matches!(
            &Snapshot::read(&dir).unwrap().registry().mcp_servers[&http].connection,
            Connection::Http { url, .. } if url == "https://example.invalid/mcp"
        ));
        assert!(!editor.dirty());
    }

    #[test]
    fn membership_saves_preserve_preset_metadata_draft() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("agent-env");
        let mut editor = Editor::with_path(Ok(dir.clone()));
        editor.add_server(McpTransportType::Stdio);
        let server = editor.draft.as_mut().unwrap();
        server.name = "Search".into();
        server.command_line = "search-mcp".into();
        editor.save_server();
        let server = editor
            .registry()
            .unwrap()
            .mcp_servers
            .keys()
            .next()
            .unwrap()
            .clone();
        assert_eq!(server, "Search");
        let preset = editor.add_preset().expect("preset created");
        editor.preset_draft.as_mut().unwrap().1.name = "Research".into();
        editor.set_preset_member(&preset, PresetMember::Mcp(&server), true);
        editor.set_preset_member(&preset, PresetMember::Skill("rust-best"), true);
        assert_eq!(editor.preset_draft.as_ref().unwrap().1.name, "Research");
        let saved_snapshot = Snapshot::read(&dir).unwrap();
        let saved_preset = &saved_snapshot.registry().presets[&preset];
        assert!(saved_preset.mcps.contains(&server));
        assert!(saved_preset.skills.contains("rust-best"));
        let renamed = editor.commit_preset_fields();
        assert_eq!(renamed.as_deref(), Some("Research"));
        assert_eq!(
            editor.registry().unwrap().presets["Research"].name,
            "Research"
        );
        assert_eq!(
            editor.preset_draft.as_ref().map(|(id, _)| id.as_str()),
            Some("Research")
        );

        Snapshot::read(&dir).unwrap().save(Edit::AddPreset).unwrap();
        editor.set_preset_member("Research", PresetMember::Mcp(&server), false);
        assert!(editor.stale);
        assert!(editor.member_error.is_some());
        assert!(
            editor.registry().unwrap().presets["Research"]
                .mcps
                .contains(&server)
        );
    }

    #[test]
    fn dirty_mcp_draft_prompts_before_navigating_to_skills_or_presets() {
        use agent_env::registry::Registry;

        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("agent-env");
        let mut editor = Editor::with_path(Ok(dir));
        let _preset_id = editor.add_preset().expect("preset created");
        editor.preset_draft.as_mut().unwrap().1.name = "Research".into();
        let preset_id = editor.commit_preset_fields().unwrap();
        assert_eq!(preset_id, "Research");

        // Duplicate preset name is rejected.
        let _second_id = editor.add_preset().expect("second preset created");
        editor.preset_draft.as_mut().unwrap().1.name = "Research".into();
        assert!(editor.commit_preset_fields().is_none());
        assert!(editor.error().unwrap().contains("already in use"));
        editor.preset_draft.as_mut().unwrap().1.name = "Writing".into();
        let second_id = editor.commit_preset_fields().unwrap();
        assert_eq!(second_id, "Writing");
        assert!(editor.error().is_none());

        // Unsaved MCP server edits prompt before navigating to Skill Library or a Preset.
        let mut workspace = Workspace {
            registry: editor,
            skills: crate::skills::Viewer::with_catalog(Ok(Registry::default())),
            ..Workspace::default()
        };
        workspace.request(Destination::Registry(Page::Library));
        workspace.registry.add_server(McpTransportType::Stdio);
        workspace.registry.draft.as_mut().unwrap().name = "Unsaved".into();
        workspace.request(Destination::Skills(crate::skills::Page::Library));
        assert!(matches!(
            workspace.registry_prompt.take(),
            Some(RegistryPrompt::Discard(Destination::Skills(
                crate::skills::Page::Library
            )))
        ));
        assert!(!workspace.is_skills());

        workspace.request(Destination::Presets);
        assert!(matches!(
            workspace.registry_prompt.take(),
            Some(RegistryPrompt::Discard(Destination::Presets))
        ));
        assert!(!workspace.is_presets());

        workspace.request(Destination::Preset(preset_id.clone()));
        assert!(matches!(
            workspace.registry_prompt.take(),
            Some(RegistryPrompt::Discard(Destination::Preset(id))) if id == preset_id
        ));
        workspace.navigate(Destination::Presets);
        assert!(workspace.is_presets());
        workspace.navigate(Destination::Preset(second_id));
        assert!(workspace.is_preset());
    }
}
