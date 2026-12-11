//! Shared internal file-backed MCP storage helper for TOML and JSON native configs.
//!
//! Keeps native config file paths, TOML/JSON parsing, atomic staging, permission
//! preservation, and staging cleanup private inside `src/agent/`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use rustix::fd::OwnedFd;
use rustix::fs::{AtFlags, FileType, Mode, OFlags, fstat, openat, renameat, statat, unlinkat};
use serde_json::{Map, Value, json};
use toml_edit::{DocumentMut, Item, Table};

use crate::fs_ops::{canonicalize_project_root, generate_nonce_hex16};
use crate::mcp::adapters::RenderOutcome;
use crate::mcp::capabilities::{Capabilities, Mapping};
use crate::mcp::exec::FaultPoint;
use crate::mcp::journal::{FileIdentity, Fingerprint, STAGING_PREFIX, STATE_PATH, Staging};
use crate::mcp::paths::{checked_file_path, open_parent, open_parent_if_exists, read_project_file};
use crate::mcp::registry::{Connection, Server, valid_id};

use super::McpEntry;

#[derive(Clone, Copy)]
pub(super) enum Format {
    Toml { section: &'static str },
    Json { section: &'static str },
}

/// Parsed whole-entry data, with Debug output redacted.
#[derive(Clone, PartialEq)]
pub(super) enum NativeEntry {
    Toml(toml::Table),
    Json(Map<String, Value>),
}

impl std::fmt::Debug for NativeEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NativeEntry { .. }")
    }
}

pub(super) struct FileMcpSpec {
    pub relative_path: &'static str,
    pub format: Format,
    pub render_connection: fn(&Connection) -> RenderOutcome<NativeEntry>,
    pub is_connection_key: fn(&str) -> bool,
}

impl FileMcpSpec {
    pub(super) fn inspect(
        &self,
        root: &Path,
        protected: &[PathBuf],
    ) -> Result<(Option<Fingerprint>, BTreeMap<String, McpEntry>)> {
        let raw = read_project_file(root, Path::new(self.relative_path), protected)?;
        let snapshot = raw.as_deref().map(Fingerprint::from_bytes);
        let doc = NativeConfig::parse(self, raw.as_deref())?;
        let mut entries = BTreeMap::new();
        for (id, entry) in doc.entries()? {
            entries.insert(id, self.to_mcp_entry(&entry)?);
        }
        Ok((snapshot, entries))
    }

    pub(super) fn preview(
        &self,
        id: &str,
        server: &Server,
        capabilities: Capabilities,
    ) -> RenderOutcome<McpEntry> {
        match self.render_entry(id, server, capabilities) {
            RenderOutcome::Rendered(entry) => match self.to_mcp_entry(&entry) {
                Ok(digest) => RenderOutcome::Rendered(digest),
                Err(_) => RenderOutcome::Unsupported(
                    "the connection cannot be serialized in the target format",
                ),
            },
            RenderOutcome::Unsupported(reason) => RenderOutcome::Unsupported(reason),
        }
    }

    fn render_entry(
        &self,
        id: &str,
        server: &Server,
        capabilities: Capabilities,
    ) -> RenderOutcome<NativeEntry> {
        use Mapping::{
            Http, HttpBearer, HttpBearerAndHeaders, HttpHeaders, Stdio, StdioIdentity, StdioRename,
        };

        if !valid_id(id) {
            return RenderOutcome::Unsupported("the server ID uses unsupported characters");
        }
        let entry = match (self.render_connection)(&server.connection) {
            RenderOutcome::Rendered(entry) => entry,
            unsupported => return unsupported,
        };
        let supports = |mapping| capabilities.mappings.contains(&mapping);
        let verified = match &server.connection {
            Connection::Stdio { env, .. } if env.is_empty() => supports(Stdio),
            Connection::Stdio { env, .. } => env.iter().all(|(dest, source)| {
                supports(if dest == source {
                    StdioIdentity
                } else {
                    StdioRename
                })
            }),
            Connection::Http {
                bearer_token_env_var,
                header_env,
                ..
            } => match (bearer_token_env_var.is_some(), !header_env.is_empty()) {
                (false, false) => supports(Http),
                (true, false) => supports(HttpBearer),
                (false, true) => supports(HttpHeaders),
                (true, true) => supports(HttpBearerAndHeaders),
            },
        };
        if !verified {
            return RenderOutcome::Unsupported(
                "this transport or credential mapping is unverified for the target and platform",
            );
        }
        RenderOutcome::Rendered(entry)
    }

    fn to_mcp_entry(&self, entry: &NativeEntry) -> Result<McpEntry> {
        let full = self.fingerprint(entry)?;
        let filtered = match entry {
            NativeEntry::Toml(values) => NativeEntry::Toml(
                values
                    .iter()
                    .filter(|(key, _)| (self.is_connection_key)(key))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
            NativeEntry::Json(values) => NativeEntry::Json(
                values
                    .iter()
                    .filter(|(key, _)| (self.is_connection_key)(key))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
        };
        let connection = self.fingerprint(&filtered)?;
        let unrelated = |key: &&String| !(self.is_connection_key)(key);
        let unrelated_keys = match entry {
            NativeEntry::Toml(fields) => fields.keys().filter(unrelated).cloned().collect(),
            NativeEntry::Json(fields) => fields.keys().filter(unrelated).cloned().collect(),
        };
        Ok(McpEntry {
            full,
            connection,
            unrelated_keys,
        })
    }

    fn fingerprint(&self, entry: &NativeEntry) -> Result<Fingerprint> {
        match entry {
            NativeEntry::Toml(fields) => toml::to_string(fields)
                .map(|canonical| Fingerprint::from_bytes(canonical.as_bytes()))
                .map_err(|_| self.invalid("entry cannot be fingerprinted")),
            NativeEntry::Json(fields) => {
                Ok(Fingerprint::from_value(&Value::Object(fields.clone())))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_changes(
        &self,
        root: &Path,
        protected: &[PathBuf],
        expected_snapshot: Option<Fingerprint>,
        changes: &[(&str, Option<&Server>)],
        capabilities: Capabilities,
        on_staged: &mut dyn FnMut(Staging) -> Result<()>,
        on_fault: &mut dyn FnMut(FaultPoint) -> Result<()>,
    ) -> Result<()> {
        let relative = Path::new(self.relative_path);
        self.check_snapshot(root, expected_snapshot, protected)?;
        if changes.is_empty() {
            return Ok(());
        }

        let live = read_project_file(root, relative, protected)?;
        let mut doc = NativeConfig::parse(self, live.as_deref())?;
        for (id, server) in changes {
            match server {
                Some(server) => match self.render_entry(id, server, capabilities) {
                    RenderOutcome::Rendered(desired) => doc.update(id, &desired)?,
                    RenderOutcome::Unsupported(reason) => {
                        bail!("MCP apply stopped: '{id}' cannot be rendered: {reason}");
                    }
                },
                None => doc.remove(id),
            }
        }
        let bytes = doc.to_bytes()?;
        let path = checked_file_path(root, relative, protected)?;
        ensure_parent(root, &path)?;
        let directory = open_parent(root, relative, protected)?;
        let parent = parent_of(&path)?;
        let stage_name = format!("{STAGING_PREFIX}{}", generate_nonce_hex16());
        on_staged(Staging {
            filename: stage_name.clone(),
            identity: None,
        })?;
        let stage = parent.join(&stage_name);
        let mut staged = create_private(&directory, &stage)?;
        let staged_metadata = staged
            .metadata()
            .map_err(|error| io("inspecting MCP staging file", &stage, error))?;
        on_fault(FaultPoint::BeforeStagingIdentity)?;
        on_staged(Staging {
            filename: stage_name.clone(),
            identity: Some(FileIdentity {
                device: staged_metadata.dev(),
                inode: staged_metadata.ino(),
            }),
        })?;
        let write = (|| -> Result<()> {
            preserve_restrictions(&staged, &path, &staged_metadata)?;
            staged
                .write_all(&bytes)
                .map_err(|error| io("writing MCP staging file", &stage, error))?;
            staged
                .sync_all()
                .map_err(|error| io("syncing MCP staging file", &stage, error))?;
            Ok(())
        })();
        if let Err(error) = write {
            let _ = unlinkat(&directory, stage_name.as_str(), AtFlags::empty());
            return Err(error);
        }
        on_fault(FaultPoint::BeforeRename)?;

        let live_stage = statat(&directory, stage_name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|error| io("rechecking MCP staging file", &stage, error.into()))?;
        let open_stage = fstat(&staged)
            .map_err(|error| io("rechecking open MCP staging file", &stage, error.into()))?;
        if FileType::from_raw_mode(live_stage.st_mode) != FileType::RegularFile
            || live_stage.st_dev != open_stage.st_dev
            || live_stage.st_ino != open_stage.st_ino
        {
            bail!(
                "unsafe MCP path '{}': staging file identity changed",
                stage.display()
            );
        }
        self.check_snapshot(root, expected_snapshot, protected)?;
        let current_directory = open_parent(root, relative, protected)?;
        replace_private(&directory, &current_directory, &stage, &path)?;
        on_fault(FaultPoint::AfterRename)?;
        File::from(directory)
            .sync_all()
            .map_err(|error| io("syncing native MCP directory", parent, error))?;
        Ok(())
    }

    pub(super) fn cleanup_staging(
        &self,
        root: &Path,
        protected: &[PathBuf],
        staging: &Staging,
        abandoned: &mut Vec<PathBuf>,
    ) -> Result<()> {
        if !Staging::is_reserved_filename(&staging.filename) {
            bail!(
                "invalid MCP state '{}': invalid staging filename",
                root.join(STATE_PATH).display()
            );
        }
        let target = Path::new(self.relative_path);
        let relative = target.with_file_name(&staging.filename);
        let path = canonicalize_project_root(root)?.join(relative);
        let Some(directory) = open_parent_if_exists(root, target, protected)? else {
            return Ok(());
        };
        let name = staging.filename.as_str();
        let metadata = match statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(meta) => meta,
            Err(rustix::io::Errno::NOENT) => return Ok(()),
            Err(error) => return Err(io("checking former MCP staging file", &path, error.into())),
        };
        if FileType::from_raw_mode(metadata.st_mode) != FileType::RegularFile
            || !staging.identity.is_some_and(|identity| {
                i128::from(identity.device) == i128::from(metadata.st_dev)
                    && i128::from(identity.inode) == i128::from(metadata.st_ino)
            })
        {
            abandoned.push(path);
            return Ok(());
        }
        unlinkat(&directory, name, AtFlags::empty())
            .map_err(|error| io("removing former MCP staging file", &path, error.into()))?;
        File::from(directory)
            .sync_all()
            .map_err(|error| io("syncing former MCP staging directory", &path, error))
    }

    pub(super) fn ignore_patterns(&self, prefix: &str) -> Vec<String> {
        let parent = Path::new(self.relative_path)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or_default()
            .trim_matches('/');
        if parent.is_empty() {
            vec![format!("/{prefix}*")]
        } else {
            vec![format!("/{parent}/{prefix}*")]
        }
    }

    fn check_snapshot(
        &self,
        root: &Path,
        expected: Option<Fingerprint>,
        protected: &[PathBuf],
    ) -> Result<()> {
        let live = read_project_file(root, Path::new(self.relative_path), protected)?;
        if live.as_deref().map(Fingerprint::from_bytes) != expected {
            bail!(
                "project state changed on disk since planning ('{}'); re-run to refresh",
                self.relative_path
            );
        }
        Ok(())
    }

    fn invalid(&self, reason: &'static str) -> anyhow::Error {
        anyhow!("invalid MCP config '{}': {reason}", self.relative_path)
    }
}

enum Document {
    Toml {
        doc: DocumentMut,
        section: &'static str,
    },
    Json {
        doc: Map<String, Value>,
        section: &'static str,
    },
}

pub(super) struct NativeConfig<'a> {
    spec: &'a FileMcpSpec,
    document: Document,
}

impl std::fmt::Debug for NativeConfig<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeConfig")
            .field("relative_path", &self.spec.relative_path)
            .finish_non_exhaustive()
    }
}

impl<'a> NativeConfig<'a> {
    pub(super) fn parse(spec: &'a FileMcpSpec, bytes: Option<&[u8]>) -> Result<Self> {
        let document = match spec.format {
            Format::Toml { section } => {
                let text = std::str::from_utf8(bytes.unwrap_or_default())
                    .map_err(|_| spec.invalid("expected UTF-8 TOML"))?;
                Document::Toml {
                    doc: text.parse().map_err(|_| spec.invalid("invalid TOML"))?,
                    section,
                }
            }
            Format::Json { section } => {
                let parsed = match bytes {
                    None => Map::new(),
                    Some(bytes) => match crate::mcp::strict_json::parse(bytes) {
                        Ok(Value::Object(object)) => object,
                        _ => return Err(spec.invalid("expected a JSON object with unique keys")),
                    },
                };
                Document::Json {
                    doc: parsed,
                    section,
                }
            }
        };
        let config = Self { spec, document };
        config.entries()?;
        Ok(config)
    }

    pub(super) fn entries(&self) -> Result<BTreeMap<String, NativeEntry>> {
        let invalid_map = || {
            self.spec
                .invalid("expected an object for the server map and each entry")
        };
        match &self.document {
            Document::Toml { doc, section } => {
                let semantic: toml::Table = toml::from_str(&doc.to_string())
                    .map_err(|_| self.spec.invalid("invalid TOML"))?;
                semantic.get(*section).map_or_else(
                    || Ok(BTreeMap::new()),
                    |servers| {
                        servers
                            .as_table()
                            .ok_or_else(invalid_map)?
                            .iter()
                            .map(|(id, value)| {
                                let entry = value.as_table().ok_or_else(invalid_map)?;
                                Ok((id.clone(), NativeEntry::Toml(entry.clone())))
                            })
                            .collect()
                    },
                )
            }
            Document::Json { doc, section } => doc.get(*section).map_or_else(
                || Ok(BTreeMap::new()),
                |servers| {
                    servers
                        .as_object()
                        .ok_or_else(invalid_map)?
                        .iter()
                        .map(|(id, value)| {
                            let entry = value.as_object().ok_or_else(invalid_map)?;
                            Ok((id.clone(), NativeEntry::Json(entry.clone())))
                        })
                        .collect()
                },
            ),
        }
    }

    pub(super) fn update(&mut self, id: &str, desired: &NativeEntry) -> Result<()> {
        let invalid_entry = || {
            self.spec
                .invalid("entry does not fit the native configuration")
        };
        match (&mut self.document, desired) {
            (Document::Toml { doc, section }, NativeEntry::Toml(fields)) => {
                let new_table = toml::to_string(fields)
                    .map_err(|_| invalid_entry())?
                    .parse::<DocumentMut>()
                    .map_err(|_| invalid_entry())?
                    .into_table();
                let servers = doc
                    .entry(section)
                    .or_insert_with(|| {
                        let mut table = Table::new();
                        table.set_implicit(true);
                        Item::Table(table)
                    })
                    .as_table_like_mut()
                    .ok_or_else(invalid_entry)?;
                if let Some(entry) = servers.get_mut(id) {
                    let entry = entry.as_table_like_mut().ok_or_else(invalid_entry)?;
                    let old_keys: Vec<_> = entry
                        .iter()
                        .filter(|(key, _)| (self.spec.is_connection_key)(key))
                        .map(|(key, _)| key.to_owned())
                        .collect();
                    for key in old_keys {
                        entry.remove(&key);
                    }
                    for (key, value) in new_table {
                        entry.insert(&key, value);
                    }
                } else {
                    servers.insert(id, Item::Table(new_table));
                }
            }
            (Document::Json { doc, section }, NativeEntry::Json(fields)) => {
                let servers = doc
                    .entry(*section)
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or_else(invalid_entry)?;
                let entry = servers
                    .entry(id)
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or_else(invalid_entry)?;
                entry.retain(|key, _| !(self.spec.is_connection_key)(key));
                entry.extend(fields.clone());
            }
            _ => return Err(invalid_entry()),
        }
        Ok(())
    }

    pub(super) fn remove(&mut self, id: &str) {
        match &mut self.document {
            Document::Toml { doc, section } => {
                if let Some(servers) = doc.get_mut(section).and_then(Item::as_table_like_mut) {
                    servers.remove(id);
                }
            }
            Document::Json { doc, section } => {
                if let Some(servers) = doc.get_mut(*section).and_then(Value::as_object_mut) {
                    servers.remove(id);
                }
            }
        }
    }

    pub(super) fn to_bytes(&self) -> Result<Vec<u8>> {
        match &self.document {
            Document::Toml { doc, .. } => Ok(doc.to_string().into_bytes()),
            Document::Json { doc, .. } => {
                let mut bytes = serde_json::to_vec_pretty(doc)
                    .map_err(|_| self.spec.invalid("configuration cannot be serialized"))?;
                bytes.push(b'\n');
                Ok(bytes)
            }
        }
    }
}

fn create_private(directory: &OwnedFd, path: &Path) -> Result<File> {
    openat(
        directory,
        file_name(path)?,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )
    .map(File::from)
    .map_err(|error| io("creating private MCP staging file", path, error.into()))
}

fn replace_private(
    directory: &OwnedFd,
    current_directory: &OwnedFd,
    stage: &Path,
    path: &Path,
) -> Result<()> {
    let inspect =
        |error: rustix::io::Errno| io("rechecking MCP parent directory", path, error.into());
    let before = fstat(directory).map_err(inspect)?;
    let live = fstat(current_directory).map_err(inspect)?;
    if before.st_dev != live.st_dev || before.st_ino != live.st_ino {
        bail!(
            "unsafe MCP path '{}': parent directory identity changed",
            path.display()
        );
    }
    renameat(directory, file_name(stage)?, directory, file_name(path)?)
        .map_err(|error| io("replacing MCP file", path, error.into()))
}

fn file_name(path: &Path) -> Result<&std::ffi::OsStr> {
    path.file_name()
        .ok_or_else(|| anyhow!("unsafe MCP path '{}': file has no filename", path.display()))
}

fn ensure_parent(root: &Path, path: &Path) -> Result<()> {
    let parent = parent_of(path)?;
    if !parent.exists() {
        let canonical_root = canonicalize_project_root(root)?;
        if parent.parent() != Some(canonical_root.as_path()) {
            bail!(
                "unsafe MCP path '{}': unexpected MCP parent directory",
                path.display()
            );
        }
        fs::create_dir(parent)
            .map_err(|error| io("creating MCP config directory", parent, error))?;
        sync_directory(&canonical_root)?;
    }
    Ok(())
}

fn preserve_restrictions(staged: &File, dest: &Path, staged_metadata: &fs::Metadata) -> Result<()> {
    let metadata = match fs::symlink_metadata(dest) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io("checking native MCP file permissions", dest, error)),
    };
    if !metadata.is_file() || staged_metadata.uid() != metadata.uid() {
        bail!(
            "unsafe MCP path '{}': could not preserve native file ownership",
            dest.display()
        );
    }
    staged
        .set_permissions(fs::Permissions::from_mode(metadata.mode() & 0o600))
        .map_err(|error| io("preserving native MCP file restrictions", dest, error))
}

pub(crate) fn sync_directory(path: &Path) -> Result<()> {
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|error| io("syncing directory", path, error))
}

fn parent_of(path: &Path) -> Result<&Path> {
    path.parent().ok_or_else(|| {
        anyhow!(
            "unsafe MCP path '{}': file has no parent directory",
            path.display()
        )
    })
}

fn io(operation: &str, path: &Path, error: std::io::Error) -> anyhow::Error {
    anyhow::Error::new(error).context(format!("{operation} '{}'", path.display()))
}
