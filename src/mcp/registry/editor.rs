//! Typed edits and guarded persistence for desktop registry authoring.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{
    AtFlags, FlockOperation, Mode, OFlags, fchmod, flock, linkat, open, openat, renameat, unlinkat,
};
use uuid::Uuid;

use super::{Connection, Preset, Registry, RegistryError, Server, Transport, parse};

const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);
const FILE_FLAGS: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);

/// One registry operation. Member edits and preset details are independent.
#[derive(Clone)]
pub enum Edit<'a> {
    /// Save a new or existing server, preserving an existing key.
    Server(Option<&'a str>, Server),
    /// Create a server with an available default name and a placeholder connection.
    AddServer(Transport),
    /// Create an empty preset with an available default name.
    AddPreset,
    /// Update the name and description of an existing preset.
    PresetDetails {
        id: &'a str,
        name: String,
        description: Option<String>,
    },
    /// Add or remove one server from a preset.
    Member {
        preset: &'a str,
        server: &'a str,
        enabled: bool,
    },
    /// Delete one server, once removed from every preset.
    DeleteServer(&'a str),
    /// Delete one preset.
    DeletePreset(&'a str),
}

/// Registry edit failures safe to show in a desktop message.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error("cannot access MCP registry: {0}")]
    Io(#[from] io::Error),
    #[error("MCP registry changed on disk. Reload and review your changes.")]
    Stale,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("Remove this server from these presets first: {}", .0.join(", "))]
    Referenced(Vec<String>),
}

#[derive(Clone, PartialEq, Eq)]
struct Revision {
    bytes: Vec<u8>,
    identity: (u64, u64),
    mode: u32,
}

struct RegistryLock(File);

impl Drop for RegistryLock {
    fn drop(&mut self) {
        // A concurrent fork may briefly inherit the descriptor before CLOEXEC.
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

/// A document snapshot used to check the expectations of the editing view.
#[derive(Clone)]
pub struct Snapshot {
    path: PathBuf,
    directory: Option<(u64, u64)>,
    revision: Option<Revision>,
    registry: Registry,
}

impl Snapshot {
    /// Open a registry for editing. Absence is represented by an empty document.
    pub fn read(path: &Path) -> Result<Self, Error> {
        let parent = parent(path)?;
        let dir = directory(parent)?;
        let revision = match &dir {
            Some(dir) => read_at(dir, filename(path)?)?,
            None => None,
        };
        let registry = revision
            .as_ref()
            .map(|r| parse(path, &r.bytes))
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            path: path.to_owned(),
            directory: dir
                .as_ref()
                .map(|dir| dir.metadata().map(|m| identity(&m)))
                .transpose()?,
            revision,
            registry,
        })
    }

    /// Current definitions displayed by the caller.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Apply a validated edit. Returns the committed snapshot and any newly created key.
    pub fn save(&self, edit: Edit<'_>) -> Result<(Self, Option<String>), Error> {
        let parent = parent(&self.path)?;
        let file = filename(&self.path)?;
        // Validate before creating anything for an absent configuration.
        if self.directory.is_none() {
            if directory(parent)?.is_some() {
                return Err(Error::Stale);
            }
            candidate(&self.registry, edit.clone(), &self.path)?;
            fs::create_dir_all(parent)?;
        }
        let dir = directory(parent)?.ok_or(Error::Stale)?;
        let dir_id = identity(&dir.metadata()?);
        if self.directory.is_some_and(|old| old != dir_id) {
            return Err(Error::Stale);
        }

        let lock = openat(
            &dir,
            "mcp.toml.lock",
            FILE_FLAGS | OFlags::RDWR | OFlags::CREATE,
            PRIVATE,
        )
        .map(File::from)
        .map_err(io::Error::from)?;
        if !lock.metadata()?.is_file() {
            return Err(Error::Invalid("Expected a regular MCP registry lock file."));
        }
        flock(&lock, FlockOperation::NonBlockingLockExclusive).map_err(io::Error::from)?;
        let _lock = RegistryLock(lock);
        if read_at(&dir, file)? != self.revision {
            return Err(Error::Stale);
        }

        let (registry, created, bytes) = candidate(&self.registry, edit, &self.path)?;
        if registry == self.registry {
            return Ok((self.clone(), created));
        }
        let temp_name = format!(".mcp-{}.tmp", Uuid::new_v4());
        let mut temp = openat(
            &dir,
            temp_name.as_str(),
            FILE_FLAGS | OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
            PRIVATE,
        )
        .map(File::from)
        .map_err(io::Error::from)?;
        let result = (|| {
            temp.write_all(&bytes)?;
            if let Some(revision) = &self.revision {
                fchmod(&temp, Mode::from_bits_truncate(revision.mode & 0o777))
                    .map_err(io::Error::from)?;
            }
            temp.sync_all()?;
            let metadata = temp.metadata()?;
            let live_dir = directory(parent)?.ok_or(Error::Stale)?;
            if identity(&live_dir.metadata()?) != dir_id || read_at(&dir, file)? != self.revision {
                return Err(Error::Stale);
            }
            if self.revision.is_none() {
                linkat(&dir, temp_name.as_str(), &dir, file, AtFlags::empty()).map_err(|err| {
                    let error = io::Error::from(err);
                    if error.kind() == io::ErrorKind::AlreadyExists {
                        Error::Stale
                    } else {
                        error.into()
                    }
                })?;
            } else {
                renameat(&dir, temp_name.as_str(), &dir, file).map_err(io::Error::from)?;
            }
            Ok((
                Self {
                    path: self.path.clone(),
                    directory: Some(dir_id),
                    revision: Some(Revision {
                        bytes,
                        identity: identity(&metadata),
                        mode: metadata.mode(),
                    }),
                    registry,
                },
                created,
            ))
        })();
        let _ = unlinkat(&dir, temp_name.as_str(), AtFlags::empty());
        result
    }
}

fn parent(path: &Path) -> Result<&Path, Error> {
    path.parent()
        .ok_or(Error::Invalid("MCP registry has no parent directory."))
}

fn filename(path: &Path) -> Result<&OsStr, Error> {
    path.file_name()
        .ok_or(Error::Invalid("MCP registry has no filename."))
}

fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

fn directory(path: &Path) -> Result<Option<File>, Error> {
    match open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map(File::from)
    .map_err(io::Error::from)
    {
        Ok(dir) => Ok(Some(dir)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn read_at(dir: &File, name: &OsStr) -> Result<Option<Revision>, Error> {
    let mut file = match openat(dir, name, FILE_FLAGS | OFlags::RDONLY, Mode::empty())
        .map(File::from)
        .map_err(io::Error::from)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(Error::Invalid("Expected a regular MCP registry file."));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(Revision {
        bytes,
        identity: identity(&metadata),
        mode: metadata.mode(),
    }))
}

fn candidate(
    original: &Registry,
    edit: Edit<'_>,
    path: &Path,
) -> Result<(Registry, Option<String>, Vec<u8>), Error> {
    let mut registry = original.clone();
    let mut created = None;
    match edit {
        Edit::Server(id, mut server) => {
            let id = existing_or_new(&registry.servers, id, &mut created)?;
            if registry
                .servers
                .get(&id)
                .is_some_and(|saved| saved.connection.transport() != server.connection.transport())
            {
                return Err(Error::Invalid("The server transport cannot be changed."));
            }
            let name = unique_name(
                server.name.as_deref().unwrap_or_default(),
                registry
                    .servers
                    .iter()
                    .filter(|(key, _)| *key != &id)
                    .filter_map(|(_, s)| s.name.as_deref()),
            )?;
            server.name = Some(name);
            registry.servers.insert(id, server);
        }
        Edit::AddServer(transport) => {
            let id = existing_or_new(&registry.servers, None, &mut created)?;
            let name = next_name(
                "New server",
                registry.servers.values().filter_map(|s| s.name.as_deref()),
            );
            registry.servers.insert(
                id,
                Server {
                    name: Some(name),
                    description: None,
                    connection: match transport {
                        Transport::Stdio => Connection::Stdio {
                            command: "false".into(),
                            args: Vec::new(),
                            env: Default::default(),
                        },
                        Transport::Http => Connection::Http {
                            url: "http://127.0.0.1:0/mcp".into(),
                            bearer_token_env_var: None,
                            header_env: Default::default(),
                        },
                    },
                },
            );
        }
        Edit::AddPreset => {
            let id = existing_or_new(&registry.presets, None, &mut created)?;
            let name = next_name(
                "New preset",
                registry.presets.values().filter_map(|p| p.name.as_deref()),
            );
            registry.presets.insert(
                id,
                Preset {
                    name: Some(name),
                    description: None,
                    members: Default::default(),
                },
            );
        }
        Edit::PresetDetails {
            id,
            name,
            description,
        } => {
            let name = unique_name(
                &name,
                registry
                    .presets
                    .iter()
                    .filter(|(key, _)| *key != id)
                    .filter_map(|(_, p)| p.name.as_deref()),
            )?;
            let preset = registry.presets.get_mut(id).ok_or(Error::Stale)?;
            preset.name = Some(name);
            preset.description = description;
        }
        Edit::Member {
            preset,
            server,
            enabled,
        } => {
            if !registry.servers.contains_key(server) {
                return Err(Error::Stale);
            }
            let members = &mut registry
                .presets
                .get_mut(preset)
                .ok_or(Error::Stale)?
                .members;
            if enabled {
                members.insert(server.to_owned());
            } else {
                members.remove(server);
            }
        }
        Edit::DeleteServer(id) => {
            let references: Vec<_> = registry
                .presets
                .values()
                .filter(|p| p.members.contains(id))
                .map(|p| p.name.clone().unwrap_or_else(|| "Unnamed preset".into()))
                .collect();
            if !references.is_empty() {
                return Err(Error::Referenced(references));
            }
            registry.servers.remove(id).ok_or(Error::Stale)?;
        }
        Edit::DeletePreset(id) => {
            registry.presets.remove(id).ok_or(Error::Stale)?;
        }
    }
    let bytes = toml::to_string(&registry)
        .map_err(|_| Error::Invalid("Could not encode the MCP registry."))?
        .into_bytes();
    if parse(path, &bytes)? != registry {
        return Err(Error::Invalid(
            "Encoded MCP registry differs from the requested edit.",
        ));
    }
    Ok((registry, created, bytes))
}

fn existing_or_new<T>(
    entries: &std::collections::BTreeMap<String, T>,
    id: Option<&str>,
    created: &mut Option<String>,
) -> Result<String, Error> {
    if let Some(id) = id {
        return entries
            .contains_key(id)
            .then(|| id.to_owned())
            .ok_or(Error::Stale);
    }
    loop {
        let id = Uuid::new_v4().to_string();
        if !entries.contains_key(&id) {
            *created = Some(id.clone());
            return Ok(id);
        }
    }
}

fn next_name<'a>(base: &str, names: impl Iterator<Item = &'a str>) -> String {
    let names: std::collections::BTreeSet<_> = names.collect();
    let mut name = base.to_owned();
    let mut suffix = 2;
    while names.contains(name.as_str()) {
        name = format!("{base} {suffix}");
        suffix += 1;
    }
    name
}

fn unique_name<'a>(name: &str, mut others: impl Iterator<Item = &'a str>) -> Result<String, Error> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::Invalid("Enter a name."));
    }
    if others.any(|other| other == name) {
        return Err(Error::Invalid("This name is already in use."));
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::registry::load;

    fn stdio(name: &str) -> Server {
        Server {
            name: Some(name.into()),
            description: None,
            connection: Connection::Stdio {
                command: "test-server".into(),
                args: vec!["".into(), "two words".into()],
                env: [("TOKEN".into(), "SOURCE_TOKEN".into())].into(),
            },
        }
    }

    #[test]
    fn guarded_round_trip_preserves_membership_and_identity() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("agent-env/mcp.toml");
        let empty = Snapshot::read(&path).unwrap();
        let (one, server) = empty.save(Edit::Server(None, stdio("Server"))).unwrap();
        let server = server.unwrap();
        assert!(Uuid::parse_str(&server).unwrap().get_version_num() == 4);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert!(matches!(empty.save(Edit::AddPreset), Err(Error::Stale)));
        let (two, preset) = one.save(Edit::AddPreset).unwrap();
        let preset = preset.unwrap();
        let (three, second) = two.save(Edit::AddPreset).unwrap();
        assert_eq!(
            three.registry.presets[&second.unwrap()].name.as_deref(),
            Some("New preset 2")
        );
        let (four, _) = three
            .save(Edit::Member {
                preset: &preset,
                server: &server,
                enabled: true,
            })
            .unwrap();
        assert!(matches!(
            four.save(Edit::DeleteServer(&server)),
            Err(Error::Referenced(_))
        ));
        let (five, _) = four
            .save(Edit::PresetDetails {
                id: &preset,
                name: "Work".into(),
                description: None,
            })
            .unwrap();
        assert!(five.registry.presets[&preset].members.contains(&server));
        assert!(matches!(
            five.save(Edit::Server(None, stdio("Server"))),
            Err(Error::Invalid(_))
        ));
        let before = fs::metadata(&path).unwrap().ino();
        five.save(Edit::Server(Some(&server), stdio("Server")))
            .unwrap();
        assert_eq!(fs::metadata(&path).unwrap().ino(), before);
        assert_eq!(load(&path).unwrap().unwrap(), five.registry);
        assert_eq!(five.registry.servers[&server], stdio("Server"));
    }

    #[test]
    fn an_existing_server_keeps_its_transport() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("mcp.toml");
        let (registry, id) = Snapshot::read(&path)
            .unwrap()
            .save(Edit::AddServer(Transport::Http))
            .unwrap();
        let id = id.unwrap();
        let before = fs::read(&path).unwrap();
        assert!(matches!(
            registry.save(Edit::Server(Some(&id), stdio("Server"))),
            Err(Error::Invalid(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(
            registry.registry().servers[&id].connection.transport(),
            Transport::Http
        );
    }

    #[test]
    fn http_registry_uses_the_resolved_config_directory() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("config");
        let alias = temp.path().join("config-link");
        fs::create_dir(&config).unwrap();
        std::os::unix::fs::symlink(&config, &alias).unwrap();
        let path = alias.join("agent-env/mcp.toml");
        let snapshot = Snapshot::read(&path).unwrap();
        let server = Server {
            name: Some("Docs".into()),
            description: None,
            connection: Connection::Http {
                url: "https://example.invalid/mcp".into(),
                bearer_token_env_var: Some("TOKEN".into()),
                header_env: [("X-Client".into(), "CLIENT".into())].into(),
            },
        };
        let (committed, id) = snapshot.save(Edit::Server(None, server.clone())).unwrap();
        let id = id.unwrap();
        let installed = config.join("agent-env/mcp.toml");
        assert_eq!(load(&installed).unwrap().unwrap().servers[&id], server);

        let bad = Server {
            connection: Connection::Http {
                url: "https://user:hidden@example.invalid/mcp".into(),
                bearer_token_env_var: None,
                header_env: Default::default(),
            },
            ..server
        };
        let before = fs::read(&installed).unwrap();
        let error = committed.save(Edit::Server(Some(&id), bad)).err().unwrap();
        assert!(!error.to_string().contains("hidden"));
        assert_eq!(fs::read(&installed).unwrap(), before);
    }

    #[test]
    fn rejects_changed_and_symlinked_destination() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("mcp.toml");
        fs::write(&path, "version = 1").unwrap();
        let first = Snapshot::read(&path).unwrap();
        let other = temp.path().join("replacement");
        fs::write(&other, "version = 1").unwrap();
        fs::rename(&other, &path).unwrap();
        assert!(matches!(first.save(Edit::AddPreset), Err(Error::Stale)));
        fs::rename(&path, &other).unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(Snapshot::read(&path).is_err());
        assert_eq!(fs::read_to_string(&other).unwrap(), "version = 1");
    }
}
