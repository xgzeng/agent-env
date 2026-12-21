//! Typed edits and guarded multi-file persistence for desktop registry authoring.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use rustix::fd::AsFd;
use rustix::fs::{
    AtFlags, FlockOperation, Mode, OFlags, flock, linkat, mkdirat, open, openat, renameat, unlinkat,
};
use rustix::io::Errno;
use uuid::Uuid;

use super::{
    MCPS_DIR, PRESETS_FILE, Registry, encode_presets, encode_server, list_toml_filenames,
    parse_presets_bytes, parse_server_bytes,
};
use crate::mcp::{Connection, McpServer, McpTransportType, valid_id};
use crate::preset::{Preset, valid_preset_name};
use crate::registry::ImportedPreset;

const LOCK_FILE: &str = "registry.lock";
const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);
const PRIVATE_DIR: Mode = Mode::RUSR.union(Mode::WUSR).union(Mode::XUSR);
const FILE_FLAGS: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);
const ACCESS_ERR: &str = "cannot access MCP registry";

/// One member reference toggled inside a preset.
#[derive(Clone, Copy)]
pub enum PresetMember<'a> {
    /// Central skill name (from Skills Manager).
    Skill(&'a str),
    /// MCP server name (matching `mcps/<name>.toml`).
    Mcp(&'a str),
}

/// How [`Edit::ImportPresets`] handles a preset whose trimmed name already exists in `presets.toml`.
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
    /// Save a new or existing server (renaming `mcps/<old>.toml` and updating preset references when the name changes).
    Server(Option<&'a str>, McpServer),
    /// Create a server with an available default name and a placeholder connection.
    AddServer(McpTransportType),
    /// Create an empty preset with an available default name.
    AddPreset,
    /// Update the name and description of an existing preset (re-keying `[presets.<name>]` when renamed).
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

enum ServerDiskOp {
    None,
    Create {
        name: String,
        bytes: Vec<u8>,
    },
    Update {
        name: String,
        bytes: Vec<u8>,
    },
    Rename {
        old_name: String,
        new_name: String,
        bytes: Vec<u8>,
    },
    Delete {
        name: String,
    },
}

struct DiskPlan {
    server: ServerDiskOp,
    presets_bytes: Option<Vec<u8>>,
}

enum CandidateOutcome {
    Ready(Registry, Option<String>, DiskPlan),
    Stale,
    Rejected(String),
}

#[derive(Clone, PartialEq, Eq)]
struct FileRevision {
    bytes: Vec<u8>,
    identity: (u64, u64),
    mode: u32,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct DiskState {
    root_dir: Option<(u64, u64)>,
    presets: Option<FileRevision>,
    mcps_dir: Option<(u64, u64)>,
    servers: BTreeMap<String, FileRevision>,
}

struct RegistryLock(File);

impl Drop for RegistryLock {
    fn drop(&mut self) {
        // A concurrent fork may briefly inherit the descriptor before CLOEXEC.
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

struct TempFileGuard<'a> {
    dir: &'a File,
    name: String,
}

impl Drop for TempFileGuard<'_> {
    fn drop(&mut self) {
        let _ = unlinkat(self.dir, self.name.as_str(), AtFlags::empty());
    }
}

/// A multi-file directory snapshot used to check the expectations of the editing view.
#[derive(Clone)]
pub struct Snapshot {
    dir: PathBuf,
    disk: DiskState,
    registry: std::sync::Arc<Registry>,
}

impl Snapshot {
    /// Open a registry directory for editing. Absence is represented by an empty document.
    ///
    /// # Errors
    ///
    /// Reports malformed TOML, invalid filenames, symlinked destinations, or I/O errors
    /// without exposing the local filesystem path.
    pub fn read(dir: &Path) -> Result<Self> {
        let Some(root_fd) = open_root_dir(dir)? else {
            return Ok(Self {
                dir: dir.to_owned(),
                disk: DiskState::default(),
                registry: Default::default(),
            });
        };
        let (disk, registry) = read_and_parse_dir(&root_fd)?;
        Ok(Self {
            dir: dir.to_owned(),
            disk,
            registry: registry.into(),
        })
    }

    /// Current definitions displayed by the caller.
    #[must_use]
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Apply a validated edit. Returns the committed snapshot, staleness, or rejection.
    ///
    /// # Errors
    ///
    /// Reports filesystem lock, permission, or I/O errors without leaking registry paths.
    pub fn save(&self, edit: Edit<'_>) -> Result<SaveOutcome> {
        let mut prevalidated = None;
        if self.disk.root_dir.is_none() {
            if open_root_dir(&self.dir)?.is_some() {
                return Ok(SaveOutcome::Stale);
            }
            match candidate(&self.registry, edit.clone()) {
                CandidateOutcome::Ready(reg, created, plan) => {
                    prevalidated = Some((reg, created, plan));
                }
                CandidateOutcome::Stale => return Ok(SaveOutcome::Stale),
                CandidateOutcome::Rejected(msg) => return Ok(SaveOutcome::Rejected(msg)),
            }
            fs::create_dir_all(&self.dir).context(ACCESS_ERR)?;
        }

        let Some(root_fd) = open_root_dir(&self.dir)? else {
            return Ok(SaveOutcome::Stale);
        };
        let root_id = dir_identity(&root_fd)?;
        if self.disk.root_dir.is_some_and(|old| old != root_id) {
            return Ok(SaveOutcome::Stale);
        }

        let _lock = acquire_registry_lock(&root_fd)?;
        let live_disk = read_disk_state(&root_fd)?;
        let expected_disk = if self.disk.root_dir.is_none() {
            DiskState {
                root_dir: Some(root_id),
                ..DiskState::default()
            }
        } else {
            self.disk.clone()
        };
        if live_disk != expected_disk {
            return Ok(SaveOutcome::Stale);
        }

        let (registry, created, plan) = match prevalidated {
            Some(ready) => ready,
            None => match candidate(&self.registry, edit) {
                CandidateOutcome::Ready(reg, created, plan) => (reg, created, plan),
                CandidateOutcome::Stale => return Ok(SaveOutcome::Stale),
                CandidateOutcome::Rejected(msg) => return Ok(SaveOutcome::Rejected(msg)),
            },
        };
        if registry == *self.registry {
            return Ok(SaveOutcome::Saved {
                snapshot: self.clone(),
                created,
            });
        }

        match self.commit_plan(&root_fd, root_id, &expected_disk, plan)? {
            CommitResult::Committed => {
                let refreshed = read_disk_state(&root_fd)?;
                Ok(SaveOutcome::Saved {
                    snapshot: Self {
                        dir: self.dir.clone(),
                        disk: refreshed,
                        registry: registry.into(),
                    },
                    created,
                })
            }
            CommitResult::Stale => Ok(SaveOutcome::Stale),
        }
    }

    fn commit_plan(
        &self,
        root_fd: &File,
        root_id: (u64, u64),
        expected_disk: &DiskState,
        plan: DiskPlan,
    ) -> Result<CommitResult> {
        let recheck_live = || -> Result<bool> {
            let Some(live_root) = open_root_dir(&self.dir)? else {
                return Ok(false);
            };
            if dir_identity(&live_root)? != root_id {
                return Ok(false);
            }
            Ok(read_disk_state(root_fd)? == *expected_disk)
        };

        let existing_presets_mode = expected_disk.presets.as_ref().map(|rev| rev.mode & 0o777);
        let presets_exists = expected_disk.presets.is_some();

        match plan.server {
            ServerDiskOp::None => {
                if let Some(presets_bytes) = plan.presets_bytes {
                    if !commit_file(
                        root_fd,
                        PRESETS_FILE,
                        "presets",
                        &presets_bytes,
                        existing_presets_mode,
                        presets_exists,
                        &recheck_live,
                    )? {
                        return Ok(CommitResult::Stale);
                    }
                    sync_dir(root_fd)?;
                }
            }
            ServerDiskOp::Create { name, bytes } => {
                let filename = format!("{name}.toml");
                let mcps_fd = ensure_mcps_dir(root_fd, expected_disk.mcps_dir)?;
                let (guard, _) = write_temp_and_sync(&mcps_fd, "mcp", &bytes, None)?;
                let expected_after_mkdir = DiskState {
                    mcps_dir: Some(dir_identity(&mcps_fd)?),
                    ..expected_disk.clone()
                };
                let Some(live_root) = open_root_dir(&self.dir)? else {
                    return Ok(CommitResult::Stale);
                };
                if dir_identity(&live_root)? != root_id
                    || read_disk_state(root_fd)? != expected_after_mkdir
                {
                    return Ok(CommitResult::Stale);
                }
                if let Err(err) = linkat(
                    &mcps_fd,
                    guard.name.as_str(),
                    &mcps_fd,
                    filename.as_str(),
                    AtFlags::empty(),
                ) {
                    let error = io::Error::from(err);
                    if error.kind() == io::ErrorKind::AlreadyExists {
                        return Ok(CommitResult::Stale);
                    }
                    return Err(error).context(ACCESS_ERR);
                }
                drop(guard);
                sync_dir(&mcps_fd)?;
                if expected_disk.mcps_dir.is_none() {
                    sync_dir(root_fd)?;
                }
            }
            ServerDiskOp::Update { name, bytes } => {
                let filename = format!("{name}.toml");
                let Some(mcps_fd) = open_subdir_nofollow(root_fd, MCPS_DIR)? else {
                    return Ok(CommitResult::Stale);
                };
                let mode = expected_disk
                    .servers
                    .get(&filename)
                    .map(|rev| rev.mode & 0o777);
                if !commit_file(
                    &mcps_fd,
                    &filename,
                    "mcp",
                    &bytes,
                    mode,
                    true,
                    &recheck_live,
                )? {
                    return Ok(CommitResult::Stale);
                }
                sync_dir(&mcps_fd)?;
            }
            ServerDiskOp::Rename {
                old_name,
                new_name,
                bytes,
            } => {
                let old_file = format!("{old_name}.toml");
                let new_file = format!("{new_name}.toml");
                let Some(mcps_fd) = open_subdir_nofollow(root_fd, MCPS_DIR)? else {
                    return Ok(CommitResult::Stale);
                };
                let mode = expected_disk
                    .servers
                    .get(&old_file)
                    .map(|rev| rev.mode & 0o777);
                let (guard, _) = write_temp_and_sync(&mcps_fd, "mcp", &bytes, mode)?;
                if !recheck_live()? {
                    return Ok(CommitResult::Stale);
                }

                if old_name.eq_ignore_ascii_case(&new_name) {
                    // Case-only rename: rename old entry first so case-insensitive filesystems
                    // (e.g. macOS APFS) update directory entry casing before atomic replacement.
                    renameat(&mcps_fd, old_file.as_str(), &mcps_fd, new_file.as_str())
                        .map_err(io::Error::from)
                        .context(ACCESS_ERR)?;
                    renameat(&mcps_fd, guard.name.as_str(), &mcps_fd, new_file.as_str())
                        .map_err(io::Error::from)
                        .context(ACCESS_ERR)?;
                    drop(guard);
                    sync_dir(&mcps_fd)?;
                    if let Some(presets_bytes) = plan.presets_bytes {
                        commit_file_direct(
                            root_fd,
                            PRESETS_FILE,
                            "presets",
                            &presets_bytes,
                            existing_presets_mode,
                            presets_exists,
                        )?;
                        sync_dir(root_fd)?;
                    }
                } else {
                    // Crash-safe rename order: create new server file -> update presets.toml -> unlink old file.
                    if let Err(err) = linkat(
                        &mcps_fd,
                        guard.name.as_str(),
                        &mcps_fd,
                        new_file.as_str(),
                        AtFlags::empty(),
                    ) {
                        let error = io::Error::from(err);
                        if error.kind() == io::ErrorKind::AlreadyExists {
                            return Ok(CommitResult::Stale);
                        }
                        return Err(error).context(ACCESS_ERR);
                    }
                    drop(guard);
                    sync_dir(&mcps_fd)?;
                    if let Some(presets_bytes) = plan.presets_bytes {
                        commit_file_direct(
                            root_fd,
                            PRESETS_FILE,
                            "presets",
                            &presets_bytes,
                            existing_presets_mode,
                            presets_exists,
                        )?;
                        sync_dir(root_fd)?;
                    }
                    unlinkat(&mcps_fd, old_file.as_str(), AtFlags::empty())
                        .map_err(io::Error::from)
                        .context(ACCESS_ERR)?;
                    sync_dir(&mcps_fd)?;
                }
            }
            ServerDiskOp::Delete { name } => {
                let filename = format!("{name}.toml");
                let Some(mcps_fd) = open_subdir_nofollow(root_fd, MCPS_DIR)? else {
                    return Ok(CommitResult::Stale);
                };
                if !recheck_live()? {
                    return Ok(CommitResult::Stale);
                }
                unlinkat(&mcps_fd, filename.as_str(), AtFlags::empty())
                    .map_err(io::Error::from)
                    .context(ACCESS_ERR)?;
                sync_dir(&mcps_fd)?;
            }
        }

        Ok(CommitResult::Committed)
    }
}

enum CommitResult {
    Committed,
    Stale,
}

fn commit_file(
    dir: &File,
    target: &str,
    prefix: &str,
    bytes: &[u8],
    mode: Option<u32>,
    replace_existing: bool,
    recheck: &impl Fn() -> Result<bool>,
) -> Result<bool> {
    let (guard, _) = write_temp_and_sync(dir, prefix, bytes, mode)?;
    if !recheck()? {
        return Ok(false);
    }
    if replace_existing {
        renameat(dir, guard.name.as_str(), dir, target)
            .map_err(io::Error::from)
            .context(ACCESS_ERR)?;
    } else if let Err(err) = linkat(dir, guard.name.as_str(), dir, target, AtFlags::empty()) {
        let error = io::Error::from(err);
        if error.kind() == io::ErrorKind::AlreadyExists {
            return Ok(false);
        }
        return Err(error).context(ACCESS_ERR);
    }
    drop(guard);
    Ok(true)
}

fn commit_file_direct(
    dir: &File,
    target: &str,
    prefix: &str,
    bytes: &[u8],
    mode: Option<u32>,
    replace_existing: bool,
) -> Result<()> {
    let (guard, _) = write_temp_and_sync(dir, prefix, bytes, mode)?;
    if replace_existing {
        renameat(dir, guard.name.as_str(), dir, target)
            .map_err(io::Error::from)
            .context(ACCESS_ERR)?;
    } else {
        linkat(dir, guard.name.as_str(), dir, target, AtFlags::empty())
            .map_err(io::Error::from)
            .context(ACCESS_ERR)?;
    }
    drop(guard);
    Ok(())
}

fn write_temp_and_sync<'a>(
    dir: &'a File,
    prefix: &str,
    bytes: &[u8],
    mode: Option<u32>,
) -> Result<(TempFileGuard<'a>, Metadata)> {
    let temp_name = format!(".{prefix}-{}.tmp", Uuid::new_v4());
    let mut temp = open_temp_file(dir, &temp_name)?;
    let guard = TempFileGuard {
        dir,
        name: temp_name,
    };
    temp.write_all(bytes).context(ACCESS_ERR)?;
    if let Some(mode) = mode {
        temp.set_permissions(fs::Permissions::from_mode(mode))
            .context(ACCESS_ERR)?;
    }
    temp.sync_all().context(ACCESS_ERR)?;
    let metadata = temp.metadata().context(ACCESS_ERR)?;
    Ok((guard, metadata))
}

fn sync_dir(dir: &File) -> Result<()> {
    dir.sync_all().context(ACCESS_ERR)
}

fn dir_identity(dir: &File) -> Result<(u64, u64)> {
    Ok(identity(&dir.metadata().context(ACCESS_ERR)?))
}

fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

fn acquire_registry_lock(dir: &File) -> Result<RegistryLock> {
    let lock = openat(
        dir,
        LOCK_FILE,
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

fn open_root_dir(path: &Path) -> Result<Option<File>> {
    match open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => Ok(Some(File::from(fd))),
        Err(Errno::NOENT) => {
            if fs::symlink_metadata(path).is_ok() {
                bail!("Cannot access MCP registry.");
            }
            Ok(None)
        }
        Err(Errno::NOTDIR) => bail!("Expected an MCP registry directory."),
        Err(err) => Err(io::Error::from(err)).context(ACCESS_ERR),
    }
}

fn open_subdir_nofollow(parent: &File, name: &str) -> Result<Option<File>> {
    match openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    ) {
        Ok(fd) => Ok(Some(File::from(fd))),
        Err(Errno::NOENT) => Ok(None),
        Err(Errno::LOOP | Errno::NOTDIR) => bail!("Expected a real MCP registry directory."),
        Err(err) => Err(io::Error::from(err)).context(ACCESS_ERR),
    }
}

fn ensure_mcps_dir(root_fd: &File, existing: Option<(u64, u64)>) -> Result<File> {
    if existing.is_none() {
        match mkdirat(root_fd, MCPS_DIR, PRIVATE_DIR) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(err) => return Err(io::Error::from(err)).context(ACCESS_ERR),
        }
    }
    open_subdir_nofollow(root_fd, MCPS_DIR)?
        .ok_or_else(|| anyhow!("MCP registry directory disappeared."))
}

fn read_regular_at(dir: &File, name: &OsStr) -> Result<Option<FileRevision>> {
    let mut file = match openat(dir, name, FILE_FLAGS | OFlags::RDONLY, Mode::empty()) {
        Ok(fd) => File::from(fd),
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP) => bail!("Expected a regular MCP registry file."),
        Err(err) => return Err(io::Error::from(err)).context(ACCESS_ERR),
    };
    let metadata = file.metadata().context(ACCESS_ERR)?;
    if !metadata.is_file() {
        bail!("Expected a regular MCP registry file.");
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).context(ACCESS_ERR)?;
    Ok(Some(FileRevision {
        bytes,
        identity: identity(&metadata),
        mode: metadata.mode(),
    }))
}

fn read_disk_state(root_fd: &File) -> Result<DiskState> {
    let root_id = dir_identity(root_fd)?;
    let presets = read_regular_at(root_fd, OsStr::new(PRESETS_FILE))?;
    let mut mcps_dir_id = None;
    let mut servers = BTreeMap::new();
    if let Some(mcps_fd) = open_subdir_nofollow(root_fd, MCPS_DIR)? {
        mcps_dir_id = Some(dir_identity(&mcps_fd)?);
        let owned_fd = mcps_fd.as_fd().try_clone_to_owned().context(ACCESS_ERR)?;
        let entries = list_toml_filenames(&owned_fd).context(ACCESS_ERR)?;
        for filename in entries {
            let Some(file_str) = filename.to_str() else {
                bail!("Invalid MCP server filename.");
            };
            let Some(rev) = read_regular_at(&mcps_fd, &filename)? else {
                continue;
            };
            servers.insert(file_str.to_owned(), rev);
        }
    }
    Ok(DiskState {
        root_dir: Some(root_id),
        presets,
        mcps_dir: mcps_dir_id,
        servers,
    })
}

fn read_and_parse_dir(root_fd: &File) -> Result<(DiskState, Registry)> {
    let disk = read_disk_state(root_fd)?;
    let mut registry = Registry::default();
    if let Some(rev) = &disk.presets {
        registry.presets = parse_presets_bytes(&rev.bytes)
            .map_err(|reason| anyhow!("Invalid presets file. {reason}."))?;
    }
    let mut seen_lower = BTreeSet::new();
    for (filename, rev) in &disk.servers {
        let stem = filename.strip_suffix(".toml").unwrap_or(filename.as_str());
        if !valid_id(stem) {
            bail!("Invalid MCP server filename '{filename}'.");
        }
        if !seen_lower.insert(stem.to_ascii_lowercase()) {
            bail!("Duplicate MCP server name '{stem}'.");
        }
        let server = parse_server_bytes(stem, &rev.bytes)
            .map_err(|reason| anyhow!("Invalid MCP server '{stem}'. {reason}."))?;
        registry.mcp_servers.insert(stem.to_owned(), server);
    }
    Ok((disk, registry))
}

fn encode_and_verify_server(server: &McpServer) -> std::result::Result<Vec<u8>, String> {
    let bytes = encode_server(server)
        .map_err(|_| "Could not encode the MCP server definition.".to_owned())?;
    match parse_server_bytes(&server.name, &bytes) {
        Ok(parsed) if parsed == *server => Ok(bytes),
        Ok(_) => Err("Encoded MCP server differs from the requested edit.".into()),
        Err(reason) => Err(format!("Invalid MCP server. {reason}.")),
    }
}

fn encode_and_verify_presets(
    presets: &BTreeMap<String, Preset>,
) -> std::result::Result<Vec<u8>, String> {
    let bytes =
        encode_presets(presets).map_err(|_| "Could not encode the presets file.".to_owned())?;
    match parse_presets_bytes(&bytes) {
        Ok(parsed) if parsed == *presets => Ok(bytes),
        Ok(_) => Err("Encoded presets differ from the requested edit.".into()),
        Err(reason) => Err(format!("Invalid presets file. {reason}.")),
    }
}

fn candidate(original: &Registry, edit: Edit<'_>) -> CandidateOutcome {
    let mut registry = original.clone();
    let mut created = None;
    let mut server_op = ServerDiskOp::None;
    let mut write_presets = false;

    match edit {
        Edit::Server(existing_id, mut server) => {
            if let Some(old_name) = existing_id {
                let Some(saved) = registry.mcp_servers.get(old_name) else {
                    return CandidateOutcome::Stale;
                };
                if saved.connection.transport() != server.connection.transport() {
                    return CandidateOutcome::Rejected(
                        "The server transport cannot be changed.".into(),
                    );
                }
            }
            let name = match unique_server_name_ci(
                &server.name,
                registry
                    .mcp_servers
                    .keys()
                    .filter(|key| existing_id.is_none_or(|old| key.as_str() != old))
                    .map(String::as_str),
            ) {
                Ok(name) => name,
                Err(msg) => return CandidateOutcome::Rejected(msg.into()),
            };
            server.name = name.clone();
            let bytes = match encode_and_verify_server(&server) {
                Ok(bytes) => bytes,
                Err(msg) => return CandidateOutcome::Rejected(msg),
            };

            match existing_id {
                None => {
                    registry.mcp_servers.insert(name.clone(), server);
                    created = Some(name.clone());
                    server_op = ServerDiskOp::Create { name, bytes };
                }
                Some(old_name) if old_name == name => {
                    registry.mcp_servers.insert(name.clone(), server);
                    server_op = ServerDiskOp::Update { name, bytes };
                }
                Some(old_name) => {
                    registry.mcp_servers.remove(old_name);
                    registry.mcp_servers.insert(name.clone(), server);
                    for preset in registry.presets.values_mut() {
                        if preset.mcps.remove(old_name) {
                            preset.mcps.insert(name.clone());
                            write_presets = true;
                        }
                    }
                    server_op = ServerDiskOp::Rename {
                        old_name: old_name.to_owned(),
                        new_name: name,
                        bytes,
                    };
                }
            }
        }
        Edit::AddServer(transport) => {
            let name = next_slug_ci(
                "new-server",
                registry.mcp_servers.keys().map(String::as_str),
            );
            let server = McpServer {
                name: name.clone(),
                description: None,
                connection: match transport {
                    McpTransportType::Stdio => Connection::Stdio {
                        command: "false".into(),
                        args: Vec::new(),
                        env: Default::default(),
                    },
                    McpTransportType::Http => Connection::Http {
                        url: "http://127.0.0.1:0/mcp".into(),
                        bearer_token_env_var: None,
                        header_env: Default::default(),
                    },
                },
            };
            let bytes = match encode_and_verify_server(&server) {
                Ok(bytes) => bytes,
                Err(msg) => return CandidateOutcome::Rejected(msg),
            };
            registry.mcp_servers.insert(name.clone(), server);
            created = Some(name.clone());
            server_op = ServerDiskOp::Create { name, bytes };
        }
        Edit::AddPreset => {
            let name = next_name("New preset", registry.presets.keys().map(String::as_str));
            registry.presets.insert(
                name.clone(),
                Preset {
                    name: name.clone(),
                    description: None,
                    skills: Default::default(),
                    mcps: Default::default(),
                },
            );
            created = Some(name);
            write_presets = true;
        }
        Edit::PresetDetails {
            id,
            name,
            description,
        } => {
            if !registry.presets.contains_key(id) {
                return CandidateOutcome::Stale;
            }
            let name = match unique_preset_name(
                &name,
                registry
                    .presets
                    .keys()
                    .filter(|key| key.as_str() != id)
                    .map(String::as_str),
            ) {
                Ok(name) => name,
                Err(msg) => return CandidateOutcome::Rejected(msg.into()),
            };
            let Some(mut preset) = registry.presets.remove(id) else {
                return CandidateOutcome::Stale;
            };
            preset.name = name.clone();
            preset.description = description;
            registry.presets.insert(name, preset);
            write_presets = true;
        }
        Edit::PresetMember {
            preset,
            member,
            enabled,
        } => {
            if let PresetMember::Mcp(server) = member
                && enabled
                && !registry.mcp_servers.contains_key(server)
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
            write_presets = true;
        }
        Edit::ImportPresets { presets, conflict } => {
            for item in presets {
                let name = item.name.trim();
                if name.is_empty() {
                    return CandidateOutcome::Rejected("Preset name cannot be empty.".into());
                }
                if !valid_preset_name(name) {
                    return CandidateOutcome::Rejected("Invalid preset name.".into());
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
                if let Some(existing) = registry.presets.get_mut(name) {
                    if conflict == ImportConflict::MergeSkills {
                        existing.skills.extend(item.skills.iter().cloned());
                        if existing.description.is_none() {
                            existing.description = description;
                        }
                    }
                    continue;
                }
                registry.presets.insert(
                    name.to_owned(),
                    Preset {
                        name: name.to_owned(),
                        description,
                        skills: item.skills.clone(),
                        mcps: Default::default(),
                    },
                );
            }
            write_presets = true;
        }
        Edit::DeleteServer(name) => {
            let references: Vec<_> = registry
                .presets
                .values()
                .filter(|p| p.mcps.contains(name))
                .map(|p| p.name.clone())
                .collect();
            if !references.is_empty() {
                return CandidateOutcome::Rejected(format!(
                    "Remove this server from these presets first: {}",
                    references.join(", ")
                ));
            }
            if registry.mcp_servers.remove(name).is_none() {
                return CandidateOutcome::Stale;
            }
            server_op = ServerDiskOp::Delete {
                name: name.to_owned(),
            };
        }
        Edit::DeletePreset(id) => {
            if registry.presets.remove(id).is_none() {
                return CandidateOutcome::Stale;
            }
            write_presets = true;
        }
    }

    let presets_bytes = if write_presets {
        match encode_and_verify_presets(&registry.presets) {
            Ok(bytes) => Some(bytes),
            Err(msg) => return CandidateOutcome::Rejected(msg),
        }
    } else {
        None
    };

    CandidateOutcome::Ready(
        registry,
        created,
        DiskPlan {
            server: server_op,
            presets_bytes,
        },
    )
}

fn next_slug_ci<'a>(base: &str, names: impl Iterator<Item = &'a str>) -> String {
    let lower: BTreeSet<String> = names.map(str::to_ascii_lowercase).collect();
    let mut name = base.to_owned();
    let mut suffix = 2;
    while lower.contains(&name.to_ascii_lowercase()) {
        name = format!("{base}-{suffix}");
        suffix += 1;
    }
    name
}

fn next_name<'a>(base: &str, names: impl Iterator<Item = &'a str>) -> String {
    let names: BTreeSet<_> = names.collect();
    let mut name = base.to_owned();
    let mut suffix = 2;
    while names.contains(name.as_str()) {
        name = format!("{base} {suffix}");
        suffix += 1;
    }
    name
}

fn unique_server_name_ci<'a>(
    name: &str,
    mut others: impl Iterator<Item = &'a str>,
) -> std::result::Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a name.");
    }
    if !valid_id(name) {
        return Err("Server name may only contain letters, numbers, hyphens, and underscores.");
    }
    if others.any(|other| other.eq_ignore_ascii_case(name)) {
        return Err("This name is already in use.");
    }
    Ok(name.to_owned())
}

fn unique_preset_name<'a>(
    name: &str,
    mut others: impl Iterator<Item = &'a str>,
) -> std::result::Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a name.");
    }
    if !valid_preset_name(name) {
        return Err("Preset name cannot contain control characters.");
    }
    if others.any(|other| other == name) {
        return Err("This name is already in use.");
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{load, mcps_dir, presets_path, server_path};

    fn stdio(name: &str) -> McpServer {
        McpServer {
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
    fn guarded_round_trip_writes_per_server_files_and_presets_separately() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("agent-env");
        let empty = Snapshot::read(&dir).unwrap();

        // Creating a server writes only mcps/<name>.toml (0600); presets.toml stays absent.
        let (one, server) = save_ok(&empty, Edit::Server(None, stdio("Server")));
        let server = server.unwrap();
        assert_eq!(server, "Server");
        let server_file = server_path(&dir, "Server");
        assert!(server_file.is_file());
        assert!(!presets_path(&dir).exists());
        assert_eq!(fs::metadata(&server_file).unwrap().mode() & 0o777, 0o600);
        let raw_server = fs::read_to_string(&server_file).unwrap();
        assert!(raw_server.starts_with("version = 1\n"));
        assert!(!raw_server.contains("[connection]"));

        // Stale empty snapshot is rejected.
        assert!(matches!(
            empty.save(Edit::AddPreset).unwrap(),
            SaveOutcome::Stale
        ));

        // Preset edits create presets.toml keyed by preset name without touching server file inode.
        let server_ino = fs::metadata(&server_file).unwrap().ino();
        let (two, preset) = save_ok(&one, Edit::AddPreset);
        let preset = preset.unwrap();
        assert_eq!(preset, "New preset");
        assert!(presets_path(&dir).is_file());
        assert_eq!(
            fs::metadata(presets_path(&dir)).unwrap().mode() & 0o777,
            0o600
        );
        assert_eq!(fs::metadata(&server_file).unwrap().ino(), server_ino);

        let (three, second) = save_ok(&two, Edit::AddPreset);
        assert_eq!(second.as_deref(), Some("New preset 2"));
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

        // Renaming preset re-keys it under "Work" in presets.toml while preserving members.
        let (five, _) = save_ok(
            &four,
            Edit::PresetDetails {
                id: &preset,
                name: "Work".into(),
                description: None,
            },
        );
        assert!(!five.registry.presets.contains_key(&preset));
        assert!(five.registry.presets["Work"].mcps.contains("Server"));
        assert!(five.registry.presets["Work"].skills.contains("rust-review"));

        // Case-insensitive duplicate server name is rejected.
        assert!(matches!(
            five.save(Edit::Server(None, stdio("server"))).unwrap(),
            SaveOutcome::Rejected(msg) if msg.contains("already in use")
        ));
        assert!(matches!(
            five.save(Edit::Server(None, stdio("Has Space"))).unwrap(),
            SaveOutcome::Rejected(msg) if msg.contains("letters, numbers, hyphens, and underscores")
        ));

        // No-op server save leaves inode untouched.
        let before = fs::metadata(&server_file).unwrap().ino();
        save_ok(&five, Edit::Server(Some("Server"), stdio("Server")));
        assert_eq!(fs::metadata(&server_file).unwrap().ino(), before);
        assert_eq!(load(&dir).unwrap().unwrap(), *five.registry);
        assert_eq!(five.registry.mcp_servers["Server"], stdio("Server"));
    }

    #[test]
    fn renaming_server_moves_file_and_updates_presets_including_case_only() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("agent-env");
        let snap = Snapshot::read(&dir).unwrap();
        let (snap, _) = save_ok(&snap, Edit::Server(None, stdio("Alpha")));
        let (snap, preset) = save_ok(&snap, Edit::AddPreset);
        let preset = preset.unwrap();
        let (snap, _) = save_ok(
            &snap,
            Edit::PresetMember {
                preset: &preset,
                member: PresetMember::Mcp("Alpha"),
                enabled: true,
            },
        );

        // Rename Alpha -> Beta.
        let (snap, _) = save_ok(&snap, Edit::Server(Some("Alpha"), stdio("Beta")));
        assert!(!server_path(&dir, "Alpha").exists());
        assert!(server_path(&dir, "Beta").is_file());
        assert!(!snap.registry().presets[&preset].mcps.contains("Alpha"));
        assert!(snap.registry().presets[&preset].mcps.contains("Beta"));
        assert_eq!(load(&dir).unwrap().unwrap(), *snap.registry());

        // Case-only rename Beta -> beta.
        let (snap, _) = save_ok(&snap, Edit::Server(Some("Beta"), stdio("beta")));
        assert!(snap.registry().mcp_servers.contains_key("beta"));
        assert!(!snap.registry().mcp_servers.contains_key("Beta"));
        assert!(snap.registry().presets[&preset].mcps.contains("beta"));
        assert_eq!(load(&dir).unwrap().unwrap(), *snap.registry());

        // Deleting last server after removing from preset leaves mcps/ intact and registry Loaded.
        let (snap, _) = save_ok(
            &snap,
            Edit::PresetMember {
                preset: &preset,
                member: PresetMember::Mcp("beta"),
                enabled: false,
            },
        );
        let (snap, _) = save_ok(&snap, Edit::DeleteServer("beta"));
        assert!(mcps_dir(&dir).is_dir());
        assert!(snap.registry().mcp_servers.is_empty());
        assert_eq!(load(&dir).unwrap().unwrap(), *snap.registry());
    }

    #[test]
    fn an_existing_server_keeps_its_transport() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("agent-env");
        let (registry, id) = save_ok(
            &Snapshot::read(&dir).unwrap(),
            Edit::AddServer(McpTransportType::Http),
        );
        let id = id.unwrap();
        let file = server_path(&dir, &id);
        let before = fs::read(&file).unwrap();
        assert!(matches!(
            registry
                .save(Edit::Server(Some(&id), stdio("Server")))
                .unwrap(),
            SaveOutcome::Rejected(_)
        ));
        assert_eq!(fs::read(&file).unwrap(), before);
        assert_eq!(
            registry.registry().mcp_servers[&id].connection.transport(),
            McpTransportType::Http
        );
    }

    #[test]
    fn http_registry_uses_the_resolved_config_directory() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("config");
        let alias = temp.path().join("config-link");
        fs::create_dir(&config).unwrap();
        std::os::unix::fs::symlink(&config, &alias).unwrap();
        let dir = alias.join("agent-env");
        let snapshot = Snapshot::read(&dir).unwrap();
        let server = McpServer {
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
        let installed_dir = config.join("agent-env");
        assert_eq!(
            load(&installed_dir).unwrap().unwrap().mcp_servers[&id],
            server
        );

        let bad = McpServer {
            connection: Connection::Http {
                url: "https://user:hidden@example.invalid/mcp".into(),
                bearer_token_env_var: None,
                header_env: Default::default(),
            },
            ..server
        };
        let installed_file = server_path(&installed_dir, &id);
        let before = fs::read(&installed_file).unwrap();
        let SaveOutcome::Rejected(message) = committed.save(Edit::Server(Some(&id), bad)).unwrap()
        else {
            panic!("expected rejected invalid server");
        };
        assert!(!message.contains("hidden"));
        assert_eq!(fs::read(&installed_file).unwrap(), before);
    }

    #[test]
    fn rejects_changed_and_symlinked_destinations() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("agent-env");
        fs::create_dir_all(mcps_dir(&dir)).unwrap();
        let presets = presets_path(&dir);
        fs::write(&presets, "version = 1\n").unwrap();
        let first = Snapshot::read(&dir).unwrap();

        // Inode swap with identical bytes triggers Stale.
        let other = temp.path().join("replacement");
        fs::write(&other, "version = 1\n").unwrap();
        fs::rename(&other, &presets).unwrap();
        assert!(matches!(
            first.save(Edit::AddPreset).unwrap(),
            SaveOutcome::Stale
        ));

        // Symlinked presets.toml is rejected without modifying target.
        fs::rename(&presets, &other).unwrap();
        std::os::unix::fs::symlink(&other, &presets).unwrap();
        assert!(Snapshot::read(&dir).is_err());
        assert_eq!(fs::read_to_string(&other).unwrap(), "version = 1\n");
        fs::remove_file(&presets).unwrap();

        // Symlinked server file inside mcps/ is rejected without modifying target.
        let target = temp.path().join("srv-target.toml");
        fs::write(
            &target,
            "version = 1\ntransport = 'stdio'\ncommand = 'ok'\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(&target, server_path(&dir, "linked")).unwrap();
        assert!(Snapshot::read(&dir).is_err());
    }

    #[test]
    fn import_presets_creates_skips_and_merges_preserving_mcps() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("agent-env");
        let snapshot = Snapshot::read(&dir).unwrap();

        let (snapshot, Some(server_id)) =
            save_ok(&snapshot, Edit::AddServer(McpTransportType::Stdio))
        else {
            panic!("expected created server");
        };
        let (snapshot, Some(existing_preset_id)) = save_ok(&snapshot, Edit::AddPreset) else {
            panic!("expected created preset");
        };
        let (snapshot, _) = save_ok(
            &snapshot,
            Edit::PresetDetails {
                id: &existing_preset_id,
                name: "Rust".into(),
                description: Some("Existing description".into()),
            },
        );
        let (snapshot, _) = save_ok(
            &snapshot,
            Edit::PresetMember {
                preset: "Rust",
                member: PresetMember::Mcp(&server_id),
                enabled: true,
            },
        );
        let (snapshot, _) = save_ok(
            &snapshot,
            Edit::PresetMember {
                preset: "Rust",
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

        let (skipped, _) = save_ok(
            &snapshot,
            Edit::ImportPresets {
                presets: &batch,
                conflict: ImportConflict::Skip,
            },
        );
        assert_eq!(skipped.registry().presets.len(), 2);
        let rust_after_skip = &skipped.registry().presets["Rust"];
        assert_eq!(
            rust_after_skip.skills,
            ["local-skill"].into_iter().map(str::to_owned).collect()
        );
        assert!(rust_after_skip.mcps.contains(&server_id));
        let (_, writing) = skipped.registry().find_preset("Writing").unwrap();
        assert_eq!(writing.description.as_deref(), Some("Writing helpers"));
        assert!(writing.skills.contains("de-slopify"));
        assert!(writing.mcps.is_empty());

        let (merged, _) = save_ok(
            &skipped,
            Edit::ImportPresets {
                presets: &batch,
                conflict: ImportConflict::MergeSkills,
            },
        );
        let rust_after_merge = &merged.registry().presets["Rust"];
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

        // Invalid skill name is rejected without modifying presets.toml.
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
