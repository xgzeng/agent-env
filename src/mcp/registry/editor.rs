//! Typed edits and guarded persistence for desktop registry authoring.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use rustix::fs::{
    AtFlags, FlockOperation, Mode, OFlags, flock, linkat, open, openat, renameat, unlinkat,
};
use uuid::Uuid;

use super::{Connection, Preset, Registry, Server, Transport, parse_bytes};
use crate::skills_manager::ImportedPreset;

const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);
const FILE_FLAGS: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);

/// One member reference toggled inside a preset.
#[derive(Clone, Copy)]
pub enum PresetMember<'a> {
    /// Central skill name (from Skills Manager).
    Skill(&'a str),
    /// MCP server ID (from `[servers]`).
    Mcp(&'a str),
}

/// How [`Edit::ImportPresets`] handles a preset whose trimmed name already exists in `registry.toml`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImportConflict {
    /// Leave existing presets with matching names unchanged.
    #[default]
    Skip,
    /// Add missing skills to matching presets while preserving existing skills, MCPs, and descriptions.
    MergeSkills,
}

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
    /// Add or remove one skill or MCP server from a preset.
    PresetMember {
        preset: &'a str,
        member: PresetMember<'a>,
        enabled: bool,
    },
    /// Import one or more presets (e.g. from Skills Manager) in a single guarded write.
    ImportPresets {
        presets: &'a [ImportedPreset],
        conflict: ImportConflict,
    },
    /// Delete one server, once removed from every preset.
    DeleteServer(&'a str),
    /// Delete one preset.
    DeletePreset(&'a str),
}

/// Result of attempting to persist an editor mutation.
#[derive(Clone)]
pub enum SaveOutcome {
    /// Edit committed; returns the refreshed snapshot and any newly created key.
    Saved {
        snapshot: Snapshot,
        created: Option<String>,
    },
    /// Registry changed on disk since the snapshot was read.
    Stale,
    /// Edit violated a validation or reference rule (message is safe to display).
    Rejected(String),
}

enum CandidateOutcome {
    Ready(Registry, Option<String>, Vec<u8>),
    Stale,
    Rejected(String),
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
    pub fn read(path: &Path) -> Result<Self> {
        let parent = parent(path)?;
        let dir = directory(parent)?;
        let revision = match &dir {
            Some(dir) => read_at(dir, filename(path)?)?,
            None => None,
        };
        let registry = revision
            .as_ref()
            .map(|r| {
                parse_bytes(&r.bytes).map_err(|reason| anyhow!("Invalid MCP registry. {reason}."))
            })
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            path: path.to_owned(),
            directory: dir
                .as_ref()
                .map(|dir| {
                    dir.metadata()
                        .context("cannot access MCP registry")
                        .map(|m| identity(&m))
                })
                .transpose()?,
            revision,
            registry,
        })
    }

    /// Current definitions displayed by the caller.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Apply a validated edit. Returns the committed snapshot, staleness, or rejection.
    pub fn save(&self, edit: Edit<'_>) -> Result<SaveOutcome> {
        let parent = parent(&self.path)?;
        let file = filename(&self.path)?;
        // Validate before creating anything for an absent configuration, reusing the result.
        let mut prevalidated = None;
        if self.directory.is_none() {
            if directory(parent)?.is_some() {
                return Ok(SaveOutcome::Stale);
            }
            match candidate(&self.registry, edit.clone()) {
                CandidateOutcome::Ready(r, c, b) => prevalidated = Some((r, c, b)),
                CandidateOutcome::Stale => return Ok(SaveOutcome::Stale),
                CandidateOutcome::Rejected(msg) => return Ok(SaveOutcome::Rejected(msg)),
            }
            fs::create_dir_all(parent).context(ACCESS_ERR)?;
        }
        let Some(dir) = directory(parent)? else {
            return Ok(SaveOutcome::Stale);
        };
        let dir_id = dir_identity(&dir)?;
        if self.directory.is_some_and(|old| old != dir_id) {
            return Ok(SaveOutcome::Stale);
        }

        let _lock = acquire_registry_lock(&dir)?;
        if read_at(&dir, file)? != self.revision {
            return Ok(SaveOutcome::Stale);
        }

        let (registry, created, bytes) = match prevalidated {
            Some(ready) => ready,
            None => match candidate(&self.registry, edit) {
                CandidateOutcome::Ready(r, c, b) => (r, c, b),
                CandidateOutcome::Stale => return Ok(SaveOutcome::Stale),
                CandidateOutcome::Rejected(msg) => return Ok(SaveOutcome::Rejected(msg)),
            },
        };
        if registry == self.registry {
            return Ok(SaveOutcome::Saved {
                snapshot: self.clone(),
                created,
            });
        }
        let temp_name = format!(".registry-{}.tmp", Uuid::new_v4());
        let mut temp = open_temp_file(&dir, &temp_name)?;
        let result = self.commit_temp_file(
            parent, &dir, dir_id, file, &temp_name, &mut temp, registry, created, bytes,
        );
        let _ = unlinkat(&dir, temp_name.as_str(), AtFlags::empty());
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_temp_file(
        &self,
        parent: &Path,
        dir: &File,
        dir_id: (u64, u64),
        file: &OsStr,
        temp_name: &str,
        temp: &mut File,
        registry: Registry,
        created: Option<String>,
        bytes: Vec<u8>,
    ) -> Result<SaveOutcome> {
        let metadata =
            write_and_sync_temp(temp, &bytes, self.revision.as_ref().map(|r| r.mode & 0o777))
                .context(ACCESS_ERR)?;
        let Some(live_dir) = directory(parent)? else {
            return Ok(SaveOutcome::Stale);
        };
        if dir_identity(&live_dir)? != dir_id || read_at(dir, file)? != self.revision {
            return Ok(SaveOutcome::Stale);
        }
        if self.revision.is_none() {
            if let Err(err) = linkat(dir, temp_name, dir, file, AtFlags::empty()) {
                let error = io::Error::from(err);
                if error.kind() == io::ErrorKind::AlreadyExists {
                    return Ok(SaveOutcome::Stale);
                }
                return Err(error).context(ACCESS_ERR);
            }
        } else {
            renameat(dir, temp_name, dir, file)
                .map_err(io::Error::from)
                .context(ACCESS_ERR)?;
        }
        Ok(SaveOutcome::Saved {
            snapshot: Self {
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
        })
    }
}

const ACCESS_ERR: &str = "cannot access MCP registry";

fn dir_identity(dir: &File) -> Result<(u64, u64)> {
    Ok(identity(&dir.metadata().context(ACCESS_ERR)?))
}

fn acquire_registry_lock(dir: &File) -> Result<RegistryLock> {
    let lock = openat(
        dir,
        "registry.toml.lock",
        FILE_FLAGS | OFlags::RDWR | OFlags::CREATE,
        PRIVATE,
    )
    .map(File::from)
    .map_err(io::Error::from)
    .context(ACCESS_ERR)?;
    if !lock.metadata().context(ACCESS_ERR)?.is_file() {
        bail!("Expected a regular MCP registry lock file.");
    }
    flock(&lock, FlockOperation::NonBlockingLockExclusive)
        .map_err(io::Error::from)
        .context(ACCESS_ERR)?;
    Ok(RegistryLock(lock))
}

fn open_temp_file(dir: &File, temp_name: &str) -> Result<File> {
    openat(
        dir,
        temp_name,
        FILE_FLAGS | OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
        PRIVATE,
    )
    .map(File::from)
    .map_err(io::Error::from)
    .context(ACCESS_ERR)
}

fn write_and_sync_temp(temp: &mut File, bytes: &[u8], mode: Option<u32>) -> io::Result<Metadata> {
    temp.write_all(bytes)?;
    if let Some(mode) = mode {
        temp.set_permissions(fs::Permissions::from_mode(mode))?;
    }
    temp.sync_all()?;
    temp.metadata()
}

fn parent(path: &Path) -> Result<&Path> {
    path.parent()
        .ok_or_else(|| anyhow!("MCP registry has no parent directory."))
}

fn filename(path: &Path) -> Result<&OsStr> {
    path.file_name()
        .ok_or_else(|| anyhow!("MCP registry has no filename."))
}

fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

fn directory(path: &Path) -> Result<Option<File>> {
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
        Err(error) => Err(error).context(ACCESS_ERR),
    }
}

fn read_at(dir: &File, name: &OsStr) -> Result<Option<Revision>> {
    let mut file = match openat(dir, name, FILE_FLAGS | OFlags::RDONLY, Mode::empty())
        .map(File::from)
        .map_err(io::Error::from)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context(ACCESS_ERR),
    };
    let metadata = file.metadata().context(ACCESS_ERR)?;
    if !metadata.is_file() {
        bail!("Expected a regular MCP registry file.");
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).context(ACCESS_ERR)?;
    Ok(Some(Revision {
        bytes,
        identity: identity(&metadata),
        mode: metadata.mode(),
    }))
}

fn candidate(original: &Registry, edit: Edit<'_>) -> CandidateOutcome {
    let mut registry = original.clone();
    let mut created = None;
    match edit {
        Edit::Server(id, mut server) => {
            let Some(id) = existing_or_new(&registry.servers, id, &mut created) else {
                return CandidateOutcome::Stale;
            };
            if registry
                .servers
                .get(&id)
                .is_some_and(|saved| saved.connection.transport() != server.connection.transport())
            {
                return CandidateOutcome::Rejected(
                    "The server transport cannot be changed.".into(),
                );
            }
            let name = match unique_server_name(
                &server.name,
                registry
                    .servers
                    .iter()
                    .filter(|(key, _)| *key != &id)
                    .map(|(_, s)| s.name.trim()),
            ) {
                Ok(name) => name,
                Err(msg) => return CandidateOutcome::Rejected(msg.into()),
            };
            server.name = name;
            registry.servers.insert(id, server);
        }
        Edit::AddServer(transport) => {
            let Some(id) = existing_or_new(&registry.servers, None, &mut created) else {
                return CandidateOutcome::Stale;
            };
            let name = next_slug(
                "new-server",
                registry.servers.values().map(|s| s.name.as_str()),
            );
            registry.servers.insert(
                id,
                Server {
                    name,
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
            let Some(id) = existing_or_new(&registry.presets, None, &mut created) else {
                return CandidateOutcome::Stale;
            };
            let name = next_name(
                "New preset",
                registry.presets.values().map(|p| p.name.as_str()),
            );
            registry.presets.insert(
                id,
                Preset {
                    name,
                    description: None,
                    skills: Default::default(),
                    mcps: Default::default(),
                },
            );
        }
        Edit::PresetDetails {
            id,
            name,
            description,
        } => {
            let name = match unique_name(
                &name,
                registry
                    .presets
                    .iter()
                    .filter(|(key, _)| *key != id)
                    .map(|(_, p)| p.name.trim()),
            ) {
                Ok(name) => name,
                Err(msg) => return CandidateOutcome::Rejected(msg.into()),
            };
            let Some(preset) = registry.presets.get_mut(id) else {
                return CandidateOutcome::Stale;
            };
            preset.name = name;
            preset.description = description;
        }
        Edit::PresetMember {
            preset,
            member,
            enabled,
        } => {
            if let PresetMember::Mcp(server) = member
                && !registry.servers.contains_key(server)
            {
                return CandidateOutcome::Stale;
            }
            if let PresetMember::Skill(skill) = member
                && enabled
                && crate::fs_ops::validate_skill_name(skill).is_err()
            {
                return CandidateOutcome::Rejected("Invalid skill name.".into());
            }
            let Some(preset_entry) = registry.presets.get_mut(preset) else {
                return CandidateOutcome::Stale;
            };
            let (set, value) = match member {
                PresetMember::Skill(name) => (&mut preset_entry.skills, name),
                PresetMember::Mcp(server) => (&mut preset_entry.mcps, server),
            };
            if enabled {
                set.insert(value.to_owned());
            } else {
                set.remove(value);
            }
        }
        Edit::ImportPresets { presets, conflict } => {
            let mut by_name: std::collections::BTreeMap<String, String> = registry
                .presets
                .iter()
                .map(|(id, preset)| (preset.name.trim().to_owned(), id.clone()))
                .collect();
            for item in presets {
                let name = item.name.trim();
                if name.is_empty() {
                    return CandidateOutcome::Rejected("Preset name cannot be empty.".into());
                }
                if item
                    .skills
                    .iter()
                    .any(|skill| crate::fs_ops::validate_skill_name(skill).is_err())
                {
                    return CandidateOutcome::Rejected("Invalid skill name.".into());
                }
                let description = item
                    .description
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                    .map(str::to_owned);
                if let Some(existing_id) = by_name.get(name).cloned() {
                    if conflict == ImportConflict::MergeSkills
                        && let Some(existing) = registry.presets.get_mut(&existing_id)
                    {
                        existing.skills.extend(item.skills.iter().cloned());
                        if existing.description.is_none() {
                            existing.description = description;
                        }
                    }
                    continue;
                }
                let mut created_id = None;
                let Some(id) = existing_or_new(&registry.presets, None, &mut created_id) else {
                    return CandidateOutcome::Stale;
                };
                by_name.insert(name.to_owned(), id.clone());
                registry.presets.insert(
                    id,
                    Preset {
                        name: name.to_owned(),
                        description,
                        skills: item.skills.clone(),
                        mcps: Default::default(),
                    },
                );
            }
        }
        Edit::DeleteServer(id) => {
            let references: Vec<_> = registry
                .presets
                .values()
                .filter(|p| p.mcps.contains(id))
                .map(|p| p.name.clone())
                .collect();
            if !references.is_empty() {
                return CandidateOutcome::Rejected(format!(
                    "Remove this server from these presets first: {}",
                    references.join(", ")
                ));
            }
            if registry.servers.remove(id).is_none() {
                return CandidateOutcome::Stale;
            }
        }
        Edit::DeletePreset(id) => {
            if registry.presets.remove(id).is_none() {
                return CandidateOutcome::Stale;
            }
        }
    }
    let Ok(bytes) = toml::to_string(&registry).map(String::into_bytes) else {
        return CandidateOutcome::Rejected("Could not encode the MCP registry.".into());
    };
    match parse_bytes(&bytes) {
        Ok(parsed) if parsed == registry => CandidateOutcome::Ready(registry, created, bytes),
        Ok(_) => CandidateOutcome::Rejected(
            "Encoded MCP registry differs from the requested edit.".into(),
        ),
        Err(reason) => CandidateOutcome::Rejected(format!("Invalid MCP registry. {reason}.")),
    }
}

fn existing_or_new<T>(
    entries: &std::collections::BTreeMap<String, T>,
    id: Option<&str>,
    created: &mut Option<String>,
) -> Option<String> {
    if let Some(id) = id {
        return entries.contains_key(id).then(|| id.to_owned());
    }
    loop {
        let id = Uuid::new_v4().to_string();
        if !entries.contains_key(&id) {
            *created = Some(id.clone());
            return Some(id);
        }
    }
}

fn next_slug<'a>(base: &str, names: impl Iterator<Item = &'a str>) -> String {
    let names: std::collections::BTreeSet<_> = names.collect();
    let mut name = base.to_owned();
    let mut suffix = 2;
    while names.contains(name.as_str()) {
        name = format!("{base}-{suffix}");
        suffix += 1;
    }
    name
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

fn unique_server_name<'a>(
    name: &str,
    others: impl Iterator<Item = &'a str>,
) -> std::result::Result<String, &'static str> {
    let name = unique_name(name, others)?;
    if !super::valid_id(&name) {
        return Err("Server name may only contain letters, numbers, hyphens, and underscores.");
    }
    Ok(name)
}

fn unique_name<'a>(
    name: &str,
    mut others: impl Iterator<Item = &'a str>,
) -> std::result::Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a name.");
    }
    if others.any(|other| other == name) {
        return Err("This name is already in use.");
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::registry::load;

    fn stdio(name: &str) -> Server {
        Server {
            name: name.into(),
            description: None,
            connection: Connection::Stdio {
                command: "test-server".into(),
                args: vec!["".into(), "two words".into()],
                env: [("TOKEN".into(), "SOURCE_TOKEN".into())].into(),
            },
        }
    }

    fn save_ok(snapshot: &Snapshot, edit: Edit<'_>) -> (Snapshot, Option<String>) {
        match snapshot.save(edit).unwrap() {
            SaveOutcome::Saved { snapshot, created } => (snapshot, created),
            SaveOutcome::Stale => panic!("unexpected stale save"),
            SaveOutcome::Rejected(msg) => panic!("unexpected rejected save: {msg}"),
        }
    }

    #[test]
    fn guarded_round_trip_preserves_membership_and_identity() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("agent-env/registry.toml");
        let empty = Snapshot::read(&path).unwrap();
        let (one, server) = save_ok(&empty, Edit::Server(None, stdio("Server")));
        let server = server.unwrap();
        assert!(Uuid::parse_str(&server).unwrap().get_version_num() == 4);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert!(matches!(
            empty.save(Edit::AddPreset).unwrap(),
            SaveOutcome::Stale
        ));
        let (two, preset) = save_ok(&one, Edit::AddPreset);
        let preset = preset.unwrap();
        let (three, second) = save_ok(&two, Edit::AddPreset);
        assert_eq!(
            three.registry.presets[&second.unwrap()].name,
            "New preset 2"
        );
        let (four, _) = save_ok(
            &three,
            Edit::PresetMember {
                preset: &preset,
                member: PresetMember::Mcp(&server),
                enabled: true,
            },
        );
        let (four, _) = save_ok(
            &four,
            Edit::PresetMember {
                preset: &preset,
                member: PresetMember::Skill("rust-review"),
                enabled: true,
            },
        );
        assert!(matches!(
            four.save(Edit::DeleteServer(&server)).unwrap(),
            SaveOutcome::Rejected(msg) if msg.contains("Remove this server from these presets first")
        ));
        let (five, _) = save_ok(
            &four,
            Edit::PresetDetails {
                id: &preset,
                name: "Work".into(),
                description: None,
            },
        );
        assert!(five.registry.presets[&preset].mcps.contains(&server));
        assert!(
            five.registry.presets[&preset]
                .skills
                .contains("rust-review")
        );
        assert!(matches!(
            five.save(Edit::Server(None, stdio("Server"))).unwrap(),
            SaveOutcome::Rejected(_)
        ));
        assert!(matches!(
            five.save(Edit::Server(None, stdio("Has Space"))).unwrap(),
            SaveOutcome::Rejected(msg) if msg.contains("letters, numbers, hyphens, and underscores")
        ));
        let before = fs::metadata(&path).unwrap().ino();
        save_ok(&five, Edit::Server(Some(&server), stdio("Server")));
        assert_eq!(fs::metadata(&path).unwrap().ino(), before);
        assert_eq!(load(&path).unwrap().unwrap(), five.registry);
        assert_eq!(five.registry.servers[&server], stdio("Server"));
    }

    #[test]
    fn an_existing_server_keeps_its_transport() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("registry.toml");
        let (registry, id) = save_ok(
            &Snapshot::read(&path).unwrap(),
            Edit::AddServer(Transport::Http),
        );
        let id = id.unwrap();
        let before = fs::read(&path).unwrap();
        assert!(matches!(
            registry
                .save(Edit::Server(Some(&id), stdio("Server")))
                .unwrap(),
            SaveOutcome::Rejected(_)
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
        let path = alias.join("agent-env/registry.toml");
        let snapshot = Snapshot::read(&path).unwrap();
        let server = Server {
            name: "Docs".into(),
            description: None,
            connection: Connection::Http {
                url: "https://example.invalid/mcp".into(),
                bearer_token_env_var: Some("TOKEN".into()),
                header_env: [("X-Client".into(), "CLIENT".into())].into(),
            },
        };
        let (committed, id) = save_ok(&snapshot, Edit::Server(None, server.clone()));
        let id = id.unwrap();
        let installed = config.join("agent-env/registry.toml");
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
        let SaveOutcome::Rejected(message) = committed.save(Edit::Server(Some(&id), bad)).unwrap()
        else {
            panic!("expected rejected invalid server");
        };
        assert!(!message.contains("hidden"));
        assert_eq!(fs::read(&installed).unwrap(), before);
    }

    #[test]
    fn rejects_changed_and_symlinked_destination() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("registry.toml");
        fs::write(&path, "version = 1").unwrap();
        let first = Snapshot::read(&path).unwrap();
        let other = temp.path().join("replacement");
        fs::write(&other, "version = 1").unwrap();
        fs::rename(&other, &path).unwrap();
        assert!(matches!(
            first.save(Edit::AddPreset).unwrap(),
            SaveOutcome::Stale
        ));
        fs::rename(&path, &other).unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(Snapshot::read(&path).is_err());
        assert_eq!(fs::read_to_string(&other).unwrap(), "version = 1");
    }

    #[test]
    fn import_presets_creates_skips_and_merges_preserving_mcps() {
        fn save(snapshot: &Snapshot, edit: Edit<'_>) -> (Snapshot, Option<String>) {
            match snapshot.save(edit).unwrap() {
                SaveOutcome::Saved { snapshot, created } => (snapshot, created),
                SaveOutcome::Stale => panic!("unexpected stale save"),
                SaveOutcome::Rejected(msg) => panic!("unexpected rejected save: {msg}"),
            }
        }

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("agent-env/registry.toml");
        let snapshot = Snapshot::read(&path).unwrap();

        let (snapshot, Some(server_id)) = save(&snapshot, Edit::AddServer(Transport::Stdio)) else {
            panic!("expected created server");
        };
        let (snapshot, Some(existing_preset_id)) = save(&snapshot, Edit::AddPreset) else {
            panic!("expected created preset");
        };
        let (snapshot, _) = save(
            &snapshot,
            Edit::PresetDetails {
                id: &existing_preset_id,
                name: "Rust".into(),
                description: Some("Existing description".into()),
            },
        );
        let (snapshot, _) = save(
            &snapshot,
            Edit::PresetMember {
                preset: &existing_preset_id,
                member: PresetMember::Mcp(&server_id),
                enabled: true,
            },
        );
        let (snapshot, _) = save(
            &snapshot,
            Edit::PresetMember {
                preset: &existing_preset_id,
                member: PresetMember::Skill("local-skill"),
                enabled: true,
            },
        );

        let batch = vec![
            ImportedPreset {
                name: "Rust".into(),
                description: Some("Incoming description".into()),
                skills: ["rust-best", "rust-review"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            },
            ImportedPreset {
                name: "Writing".into(),
                description: Some("Writing helpers".into()),
                skills: ["de-slopify"].into_iter().map(str::to_owned).collect(),
            },
        ];

        // Skip mode leaves existing Rust preset intact and creates Writing.
        let (skipped, _) = save(
            &snapshot,
            Edit::ImportPresets {
                presets: &batch,
                conflict: ImportConflict::Skip,
            },
        );
        assert_eq!(skipped.registry().presets.len(), 2);
        let rust_after_skip = &skipped.registry().presets[&existing_preset_id];
        assert_eq!(
            rust_after_skip.skills,
            ["local-skill"].into_iter().map(str::to_owned).collect()
        );
        assert!(rust_after_skip.mcps.contains(&server_id));
        let (_, writing) = skipped.registry().find_preset("Writing").unwrap();
        assert_eq!(writing.description.as_deref(), Some("Writing helpers"));
        assert!(writing.skills.contains("de-slopify"));
        assert!(writing.mcps.is_empty());

        // MergeSkills adds incoming skills to Rust while preserving existing skills, MCPs, and description.
        let (merged, _) = save(
            &skipped,
            Edit::ImportPresets {
                presets: &batch,
                conflict: ImportConflict::MergeSkills,
            },
        );
        let rust_after_merge = &merged.registry().presets[&existing_preset_id];
        assert_eq!(
            rust_after_merge.description.as_deref(),
            Some("Existing description")
        );
        assert_eq!(
            rust_after_merge.skills,
            ["local-skill", "rust-best", "rust-review"]
                .into_iter()
                .map(str::to_owned)
                .collect()
        );
        assert!(rust_after_merge.mcps.contains(&server_id));

        // Invalid skill name is rejected without modifying registry.toml.
        let invalid = vec![ImportedPreset {
            name: "Bad".into(),
            description: None,
            skills: ["../bad"].into_iter().map(str::to_owned).collect(),
        }];
        assert!(matches!(
            merged
                .save(Edit::ImportPresets {
                    presets: &invalid,
                    conflict: ImportConflict::Skip,
                })
                .unwrap(),
            SaveOutcome::Rejected(_)
        ));
    }
}
