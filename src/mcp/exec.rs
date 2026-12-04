//! Durable, per-file MCP execution. Callers share the project lock with the skill executor.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::error::{AppError, HardBlocker};
use crate::fs_ops::{ProjectLock, canonicalize_project_root, generate_nonce_hex16};

use super::journal::{
    FileIdentity, Fingerprint, Ownership, PendingFile, STAGING_PREFIX, STATE_PATH, Staging, State,
};
use rustix::fd::OwnedFd;
use rustix::fs::{AtFlags, FileType, Mode, OFlags, fstat, openat, renameat, statat, unlinkat};

use super::paths::{checked_file_path, open_parent};
use super::plan::{Action, ActionKind, FilePlan, Plan, read_native};

/// Outcome of applying the MCP portion of a preflighted project plan.
#[derive(Debug, Default)]
pub struct Outcome {
    /// All actions in files whose ownership state was finalized.
    pub completed: Vec<(super::paths::Target, Action)>,
    /// Actions still pending on disk or awaiting checked recovery.
    pub pending: Vec<(super::paths::Target, Action)>,
    /// Redacted planning notices to carry through apply.
    pub warnings: Vec<String>,
    /// Earlier staging records whose identity could not be verified for removal.
    pub abandoned: Vec<PathBuf>,
    /// Error that stopped the remaining actions, if any.
    pub failure: Option<AppError>,
}

/// Approval of the current plan obtained from the CLI or TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approval {
    /// Only unguarded or exactly journal-approved actions may proceed.
    None,
    /// The caller has approved the confirmable actions in this exact plan.
    Confirmed,
}

/// File boundaries for deterministic interruption and concurrency tests.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultPoint {
    BeforeFile,
    BeforeStagingIdentity,
    BeforeRename,
    AfterRename,
    BeforeFinalize,
}

/// Executes a scoped plan already refreshed while holding the shared project lock.
///
/// The caller must hold the lock from revalidation through execution. Manifest writes
/// must be durable before calling this function. All project file snapshots are checked
/// before the first native change, then each file is rechecked just before replacement.
#[must_use]
pub fn apply_locked(
    root: &Path,
    protected: &[PathBuf],
    plan: &Plan,
    approval: Approval,
    lock: &ProjectLock,
) -> Outcome {
    apply_locked_with_hook(root, protected, plan, approval, lock, |_, _| Ok(()))
}

/// Executes a locked plan with deterministic interruption hooks.
#[doc(hidden)]
#[must_use]
pub fn apply_locked_with_hook(
    root: &Path,
    protected: &[PathBuf],
    plan: &Plan,
    approval: Approval,
    _lock: &ProjectLock,
    mut hook: impl FnMut(FaultPoint, super::paths::Target) -> Result<(), AppError>,
) -> Outcome {
    let mut output = Outcome {
        warnings: plan.warnings.clone(),
        pending: plan
            .files
            .iter()
            .flat_map(|file| {
                file.actions
                    .iter()
                    .cloned()
                    .map(|action| (file.target, action))
            })
            .collect(),
        ..Outcome::default()
    };
    if let Err(error) = apply_files(root, protected, plan, approval, &mut output, &mut hook) {
        output.failure = Some(error);
    }
    output
}

fn apply_files(
    root: &Path,
    protected: &[PathBuf],
    plan: &Plan,
    approval: Approval,
    output: &mut Outcome,
    hook: &mut impl FnMut(FaultPoint, super::paths::Target) -> Result<(), AppError>,
) -> Result<(), AppError> {
    if !plan.blockers.is_empty() {
        return Err(AppError::McpApply {
            reason: plan.blockers.join("\n"),
        });
    }
    if approval == Approval::None
        && plan
            .files
            .iter()
            .flat_map(|file| &file.actions)
            .any(|action| action.confirm && !action.transition.approved)
    {
        return Err(AppError::McpApply {
            reason: "confirmation required for MCP actions".into(),
        });
    }
    for file in &plan.files {
        check_snapshot(root, file, protected)?;
    }
    if !plan.has_changes() {
        return Ok(());
    }
    let (mut state, snapshot) = State::read_snapshot(root, protected)?;
    if snapshot != plan.state_snapshot {
        return Err(HardBlocker::StaleSnapshot {
            changed_file: STATE_PATH.into(),
        }
        .into());
    }
    for file in &plan.files {
        if !file.pending && file.actions.is_empty() {
            continue;
        }
        hook(FaultPoint::BeforeFile, file.target)?;
        apply_file(root, protected, file, approval, &mut state, output, hook)?;
        output.completed.extend(
            file.actions
                .iter()
                .cloned()
                .map(|action| (file.target, action)),
        );
        output.pending.retain(|(target, _)| *target != file.target);
    }
    Ok(())
}

fn apply_file(
    root: &Path,
    protected: &[PathBuf],
    file: &FilePlan,
    approval: Approval,
    state: &mut State,
    output: &mut Outcome,
    hook: &mut impl FnMut(FaultPoint, super::paths::Target) -> Result<(), AppError>,
) -> Result<(), AppError> {
    check_snapshot(root, file, protected)?;
    let relative = Path::new(file.target.relative_path());
    let path = checked_file_path(root, relative, protected)?;
    let parent = parent_of(&path)?;
    if let Some(staging) = state
        .pending
        .get(&file.target)
        .and_then(|pending| pending.staging.as_ref())
    {
        cleanup_stage(root, relative, staging, protected, &mut output.abandoned)?;
    }
    for action in file
        .actions
        .iter()
        .filter(|action| action.kind == ActionKind::Recover)
    {
        sync_directory(parent)?;
        record_ownership(state, file.target, action);
    }

    if let Some(bytes) = &file.replacement {
        ensure_parent(root, &path)?;
        let filename = format!("{STAGING_PREFIX}{}", generate_nonce_hex16());
        let mut entries = BTreeMap::new();
        for action in &file.actions {
            if action.kind != ActionKind::Recover
                && action.transition.before != action.transition.after
            {
                let mut transition = action.transition.clone();
                transition.approved |= action.confirm && approval == Approval::Confirmed;
                entries.insert(action.server.clone(), transition);
            }
        }
        state.pending.insert(
            file.target,
            PendingFile {
                entries,
                staging: Some(Staging {
                    filename: filename.clone(),
                    identity: None,
                }),
            },
        );
        write_state(root, protected, state)?;

        let stage_relative = relative.with_file_name(&filename);
        let stage = checked_file_path(root, &stage_relative, protected)?;
        let directory = open_parent(root, relative, protected)?;
        let mut staged = create_private(&directory, &stage)?;
        hook(FaultPoint::BeforeStagingIdentity, file.target)?;
        let metadata = staged
            .metadata()
            .map_err(|error| io("inspecting MCP staging file", &stage, error))?;
        if let Some(record) = state
            .pending
            .get_mut(&file.target)
            .and_then(|pending| pending.staging.as_mut())
        {
            record.identity = Some(FileIdentity {
                device: metadata.dev(),
                inode: metadata.ino(),
            });
        }
        write_state(root, protected, state)?;
        staged
            .write_all(bytes)
            .map_err(|error| io("writing MCP staging file", &stage, error))?;
        check_snapshot(root, file, protected)?;
        preserve_restrictions(&staged, &path, &metadata)?;
        staged
            .sync_all()
            .map_err(|error| io("syncing MCP staging file", &stage, error))?;
        let path = checked_file_path(root, relative, protected)?;
        let stage = checked_file_path(root, &stage_relative, protected)?;
        hook(FaultPoint::BeforeRename, file.target)?;
        let live_stage = statat(&directory, filename.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|error| io("rechecking MCP staging file", &stage, error.into()))?;
        let open_stage = fstat(&staged)
            .map_err(|error| io("rechecking open MCP staging file", &stage, error.into()))?;
        if FileType::from_raw_mode(live_stage.st_mode) != FileType::RegularFile
            || live_stage.st_dev != open_stage.st_dev
            || live_stage.st_ino != open_stage.st_ino
        {
            return Err(AppError::UnsafeMcpPath {
                path: stage,
                reason: "staging file identity changed",
            });
        }
        check_snapshot(root, file, protected)?;
        let current_directory = open_parent(root, relative, protected)?;
        replace_private(&directory, &current_directory, &stage, &path)?;
        hook(FaultPoint::AfterRename, file.target)?;
        File::from(directory)
            .sync_all()
            .map_err(|error| io("syncing native MCP directory", parent, error))?;
    }

    hook(FaultPoint::BeforeFinalize, file.target)?;
    for action in &file.actions {
        record_ownership(state, file.target, action);
    }
    state.pending.remove(&file.target);
    write_state(root, protected, state)
}

fn record_ownership(state: &mut State, target: super::paths::Target, action: &Action) {
    match action.transition.ownership {
        Ownership::Managed(hash) => {
            state
                .owned
                .entry(target)
                .or_default()
                .insert(action.server.clone(), hash);
        }
        Ownership::Removed => {
            if let Some(owned) = state.owned.get_mut(&target) {
                owned.remove(&action.server);
                if owned.is_empty() {
                    state.owned.remove(&target);
                }
            }
        }
    }
}

fn check_snapshot(root: &Path, file: &FilePlan, protected: &[PathBuf]) -> Result<(), AppError> {
    let live = read_native(root, file.target, protected)?;
    if live.as_deref().map(Fingerprint::from_bytes) != file.snapshot {
        return Err(HardBlocker::StaleSnapshot {
            changed_file: file.target.relative_path().into(),
        }
        .into());
    }
    Ok(())
}

fn cleanup_stage(
    root: &Path,
    target: &Path,
    staging: &Staging,
    protected: &[PathBuf],
    abandoned: &mut Vec<PathBuf>,
) -> Result<(), AppError> {
    if !Staging::is_reserved_filename(&staging.filename) {
        return Err(AppError::InvalidMcpState {
            path: root.join(STATE_PATH),
            reason: "invalid staging filename",
        });
    }
    let relative = target.with_file_name(&staging.filename);
    let path = canonicalize_project_root(root)?.join(relative);
    let directory = match open_parent(root, target, protected) {
        Ok(directory) => directory,
        Err(AppError::Io { source, .. }) if source.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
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

pub(crate) fn write_state(
    root: &Path,
    protected: &[PathBuf],
    state: &State,
) -> Result<(), AppError> {
    let relative = Path::new(STATE_PATH);
    let path = checked_file_path(root, relative, protected)?;
    ensure_parent(root, &path)?;
    let mut bytes = serde_json::to_vec_pretty(state).map_err(|_| AppError::InvalidMcpState {
        path: path.clone(),
        reason: "state cannot be serialized",
    })?;
    bytes.push(b'\n');
    let stage_relative = relative.with_file_name(format!(
        ".skills-companion-mcp-state.tmp.{}",
        generate_nonce_hex16()
    ));
    let stage = checked_file_path(root, &stage_relative, protected)?;
    let directory = open_parent(root, relative, protected)?;
    let mut file = create_private(&directory, &stage)?;
    let result = (|| {
        file.write_all(&bytes)
            .map_err(|error| io("writing MCP state", &stage, error))?;
        file.sync_all()
            .map_err(|error| io("syncing MCP state", &stage, error))?;
        let path = checked_file_path(root, relative, protected)?;
        let current_directory = open_parent(root, relative, protected)?;
        replace_private(&directory, &current_directory, &stage, &path)?;
        File::from(current_directory)
            .sync_all()
            .map_err(|error| io("syncing MCP state directory", &path, error))
    })();
    if result.is_err()
        && let Some(name) = stage.file_name()
    {
        let _ = unlinkat(&directory, name, AtFlags::empty());
    }
    result
}

fn create_private(directory: &OwnedFd, path: &Path) -> Result<File, AppError> {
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
) -> Result<(), AppError> {
    let inspect =
        |error: rustix::io::Errno| io("rechecking MCP parent directory", path, error.into());
    let before = fstat(directory).map_err(inspect)?;
    let live = fstat(current_directory).map_err(inspect)?;
    if before.st_dev != live.st_dev || before.st_ino != live.st_ino {
        return Err(AppError::UnsafeMcpPath {
            path: path.to_path_buf(),
            reason: "parent directory identity changed",
        });
    }
    renameat(directory, file_name(stage)?, directory, file_name(path)?)
        .map_err(|error| io("replacing MCP file", path, error.into()))
}

fn file_name(path: &Path) -> Result<&std::ffi::OsStr, AppError> {
    path.file_name().ok_or_else(|| AppError::UnsafeMcpPath {
        path: path.to_path_buf(),
        reason: "file has no filename",
    })
}

fn ensure_parent(root: &Path, path: &Path) -> Result<(), AppError> {
    let parent = parent_of(path)?;
    if !parent.exists() {
        let canonical_root = canonicalize_project_root(root)?;
        if parent.parent() != Some(canonical_root.as_path()) {
            return Err(AppError::UnsafeMcpPath {
                path: path.to_path_buf(),
                reason: "unexpected MCP parent directory",
            });
        }
        fs::create_dir(parent)
            .map_err(|error| io("creating MCP config directory", parent, error))?;
        sync_directory(&canonical_root)?;
    }
    Ok(())
}

fn preserve_restrictions(
    staged: &File,
    dest: &Path,
    staged_metadata: &fs::Metadata,
) -> Result<(), AppError> {
    let metadata = match fs::symlink_metadata(dest) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io("checking native MCP file permissions", dest, error)),
    };
    if !metadata.is_file() || staged_metadata.uid() != metadata.uid() {
        return Err(AppError::UnsafeMcpPath {
            path: dest.to_path_buf(),
            reason: "could not preserve native file ownership",
        });
    }
    staged
        .set_permissions(fs::Permissions::from_mode(metadata.mode() & 0o600))
        .map_err(|error| io("preserving native MCP file restrictions", dest, error))
}

pub(crate) fn sync_directory(path: &Path) -> Result<(), AppError> {
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|error| io("syncing directory", path, error))
}

fn parent_of(path: &Path) -> Result<&Path, AppError> {
    path.parent().ok_or_else(|| AppError::UnsafeMcpPath {
        path: path.to_path_buf(),
        reason: "file has no parent directory",
    })
}

fn io(operation: &str, path: &Path, error: std::io::Error) -> AppError {
    AppError::io(format!("{operation} '{}'", path.display()), error)
}
