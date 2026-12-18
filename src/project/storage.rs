//! Deployment state stored on the stable inode that holds the project lock.

use std::fs::File;
use std::io::{Seek, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use rustix::fs::{AtFlags, Mode, OFlags, openat, renameat, statat, unlinkat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use toml::Table;

use crate::fs_ops::{ProjectLock, generate_nonce_hex16};
use crate::hash::to_lower_hex;
use crate::project::paths::{checked_file_path, open_parent, read_project_file};

pub(crate) const RECOVERY_PATH: &str = ".agent-env.lock.recovery";
pub(crate) const STAGE_PREFIX: &str = ".agent-env.lock.tmp.";
const STATE_VERSION: u32 = 1;
const CHECKSUM_PREFIX: &str = "# sha256: ";
const CHECKSUM_LINE_LEN: usize = 65;

#[derive(Clone, Copy)]
pub(crate) enum Section {
    Skills,
    Mcp,
}

// Decode each domain only when requested. A scoped write preserves the other section's values.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skills: Option<Table>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mcp: Option<Table>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            skills: None,
            mcp: None,
        }
    }
}

pub(crate) fn read_section(
    root: &Path,
    protected: &[PathBuf],
    section: Section,
) -> Result<Option<Table>> {
    let state = load(root, protected)?;
    Ok(match section {
        Section::Skills => state.skills,
        Section::Mcp => state.mcp,
    })
}

fn load(root: &Path, protected: &[PathBuf]) -> Result<State> {
    let relative = Path::new(ProjectLock::REL_PATH);
    let path = checked_file_path(root, relative, protected)?;
    let recovery = Path::new(RECOVERY_PATH);
    // Recovery is atomically published before the primary inode is touched. A lock-free
    // reader that races with publication or removal may see a torn primary read, in
    // which case it retries with the recovery file or the newly synced primary.
    for attempt in 0..3 {
        if let Some(bytes) = read_project_file(root, recovery, protected)? {
            return decode(&path, &bytes);
        }
        let bytes = read_project_file(root, relative, protected)?.unwrap_or_default();
        if bytes.is_empty() {
            return Ok(State::default());
        }
        match decode(&path, &bytes) {
            Ok(state) => return Ok(state),
            Err(error) if attempt == 2 => return Err(error),
            Err(_) => continue,
        }
    }
    unreachable!("last attempt returns the decode result")
}

fn encode(path: &Path, state: &State) -> Result<Vec<u8>> {
    let payload =
        toml::to_string_pretty(state).map_err(|_| invalid_state(path, "cannot serialize TOML"))?;
    let mut bytes = CHECKSUM_PREFIX.as_bytes().to_vec();
    bytes.extend_from_slice(checksum_line(payload.as_bytes()).as_bytes());
    bytes.extend_from_slice(payload.as_bytes());
    Ok(bytes)
}

fn decode(path: &Path, bytes: &[u8]) -> Result<State> {
    let (digest, payload) = bytes
        .strip_prefix(CHECKSUM_PREFIX.as_bytes())
        .and_then(|bytes| bytes.split_at_checked(CHECKSUM_LINE_LEN))
        .ok_or_else(|| invalid_state(path, "expected a TOML snapshot with a SHA-256 checksum"))?;
    if digest != checksum_line(payload).as_bytes() {
        return Err(invalid_state(path, "invalid checksum"));
    }
    let payload =
        std::str::from_utf8(payload).map_err(|_| invalid_state(path, "expected UTF-8 TOML"))?;
    let state: State = toml::from_str(payload).map_err(|_| invalid_state(path, "invalid TOML"))?;
    if state.version != STATE_VERSION {
        bail!(
            "unsupported schema version {} in '{}' (max supported: {}); please upgrade agent-env",
            state.version,
            path.display(),
            STATE_VERSION
        );
    }
    Ok(state)
}

fn invalid_state(path: &Path, reason: &'static str) -> anyhow::Error {
    anyhow!("invalid project state '{}': {reason}", path.display())
}

fn checksum_line(payload: &[u8]) -> String {
    let mut checksum = to_lower_hex(&Sha256::digest(payload));
    checksum.push('\n');
    checksum
}

pub(crate) fn recovery_pending(root: &Path) -> bool {
    root.join(RECOVERY_PATH).exists()
}

/// Completes a published state write under the advisory lock.
pub(crate) fn recover(lock: &ProjectLock, protected: &[PathBuf]) -> Result<()> {
    let Some(bytes) = read_project_file(lock.project_root(), Path::new(RECOVERY_PATH), protected)?
    else {
        return Ok(());
    };
    decode(lock.path(), &bytes)?;
    install(lock, &locked_parent(lock, protected)?, &bytes)
}

pub(crate) fn write_section(
    lock: &ProjectLock,
    protected: &[PathBuf],
    section: Section,
    value: &impl Serialize,
) -> Result<()> {
    let root = lock.project_root();
    let mut state = load(root, protected)?;
    let value = Table::try_from(value)
        .map_err(|_| invalid_state(lock.path(), "cannot serialize project state section"))?;
    let current = match section {
        Section::Skills => &mut state.skills,
        Section::Mcp => &mut state.mcp,
    };
    if current.as_ref() == Some(&value) && !recovery_pending(root) {
        return Ok(());
    }
    *current = Some(value);
    persist(lock, protected, &state)
}

fn persist(lock: &ProjectLock, protected: &[PathBuf], state: &State) -> Result<()> {
    let path = lock.path();
    let bytes = encode(path, state)?;
    let parent = locked_parent(lock, protected)?;
    let io_error = |error| state_io_error(path, error);
    let stage = format!("{STAGE_PREFIX}{}", generate_nonce_hex16());
    let mut staged = openat(
        &parent,
        stage.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )
    .map(File::from)
    .map_err(|error| io_error(error.into()))?;
    let publish = (|| {
        staged.write_all(&bytes).map_err(io_error)?;
        staged.sync_all().map_err(io_error)?;
        renameat(&parent, stage.as_str(), &parent, recovery_name())
            .map_err(|error| io_error(error.into()))
    })();
    if publish.is_err() {
        let _ = unlinkat(&parent, stage.as_str(), AtFlags::empty());
    }
    publish?;
    install(lock, &parent, &bytes)
}

fn recovery_name() -> &'static std::ffi::OsStr {
    Path::new(RECOVERY_PATH)
        .file_name()
        .expect("recovery path includes filename")
}

fn locked_parent(lock: &ProjectLock, protected: &[PathBuf]) -> Result<File> {
    let relative = Path::new(ProjectLock::REL_PATH);
    let parent = open_parent(lock.project_root(), relative, protected)?;
    let lock_name = relative.file_name().expect("lock path includes filename");
    let io_error = |error| state_io_error(lock.path(), error);
    let metadata = lock.file.metadata().map_err(io_error)?;
    let live = statat(&parent, lock_name, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|error| io_error(error.into()))?;
    if i128::from(live.st_dev) != i128::from(metadata.dev())
        || i128::from(live.st_ino) != i128::from(metadata.ino())
        || metadata.nlink() != 1
    {
        bail!(
            "project state changed on disk since planning ('{}'); re-run to refresh",
            ProjectLock::REL_PATH
        );
    }
    Ok(File::from(parent))
}

fn install(lock: &ProjectLock, directory: &File, bytes: &[u8]) -> Result<()> {
    let io_error = |error| state_io_error(lock.path(), error);
    directory.sync_all().map_err(io_error)?;

    let mut file = &lock.file;
    file.rewind().map_err(io_error)?;
    file.write_all(bytes).map_err(io_error)?;
    file.set_len(bytes.len() as u64).map_err(io_error)?;
    file.sync_all().map_err(io_error)?;
    unlinkat(directory, recovery_name(), AtFlags::empty())
        .map_err(|error| io_error(error.into()))?;
    directory.sync_all().map_err(io_error)
}

fn state_io_error(path: &Path, error: std::io::Error) -> anyhow::Error {
    anyhow::Error::new(error).context(format!("persisting project state '{}'", path.display()))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    use tempfile::TempDir;

    use crate::fs_ops::{LockOutcome, ProjectLock};
    use crate::project::ledger::StateLedger;
    use crate::project::mcp::journal;

    use super::{RECOVERY_PATH, Section, checksum_line, load, recover, write_section};

    fn acquire_lock(root: &std::path::Path) -> ProjectLock {
        match ProjectLock::try_acquire(root, &[]).unwrap() {
            LockOutcome::Acquired(lock) => lock,
            LockOutcome::Blocked(blocker) => panic!("unexpected lock blocker: {blocker}"),
        }
    }

    #[test]
    fn recovers_a_torn_state_write_without_replacing_the_locked_inode() {
        let project = TempDir::new().unwrap();
        let root = project.path();
        let lock = acquire_lock(root);
        let inode = fs::metadata(lock.path()).unwrap().ino();
        let skills = StateLedger::default();
        let mcp = journal::State::default();
        skills.save(&lock, &[]).unwrap();
        mcp.save(&lock, &[]).unwrap();
        let expected = fs::read(lock.path()).unwrap();
        let document: toml::Table = std::str::from_utf8(&expected).unwrap().parse().unwrap();
        assert!(document.contains_key("skills"));
        assert!(document.contains_key("mcp"));

        // Simulate interruption after publishing recovery, during the in-place write.
        let recovery_path = root.join(RECOVERY_PATH);
        fs::write(&recovery_path, &expected).unwrap();
        fs::write(lock.path(), &expected[..70]).unwrap();
        drop(lock);

        assert_eq!(StateLedger::load(root).unwrap(), skills);
        assert_eq!(journal::State::load(root, &[]).unwrap(), mcp);
        assert!(
            recovery_path.is_file(),
            "read-only loads leave the recovery copy on disk"
        );
        let lock = acquire_lock(root);
        recover(&lock, &[]).unwrap();
        assert_eq!(fs::read(lock.path()).unwrap(), expected);
        assert_eq!(fs::metadata(lock.path()).unwrap().ino(), inode);
        assert!(!recovery_path.exists());
        assert!(matches!(
            ProjectLock::try_acquire(root, &[]).unwrap(),
            LockOutcome::Blocked(ref b) if b.to_string().contains("is held by another agent-env process")
        ));

        fs::write(lock.path(), &expected[..70]).unwrap();
        assert!(StateLedger::load(root).is_err());

        let json = br#"{"version":1}"#;
        let mut bytes = checksum_line(json).into_bytes();
        bytes.extend_from_slice(json);
        fs::write(lock.path(), bytes).unwrap();
        let msg = format!("{:#}", StateLedger::load(root).unwrap_err());
        assert!(msg.contains("invalid project state"), "{msg}");
    }

    #[test]
    fn scoped_writes_preserve_sections_they_cannot_decode() {
        let project = TempDir::new().unwrap();
        let root = project.path();
        let lock = acquire_lock(root);
        let unsupported_skills: toml::Table = r#"version = 42
future = ["skills"]"#
            .parse()
            .unwrap();
        write_section(&lock, &[], Section::Skills, &unsupported_skills).unwrap();
        journal::State::default().save(&lock, &[]).unwrap();

        let state = load(root, &[]).unwrap();
        assert_eq!(state.skills.unwrap(), unsupported_skills);
        let msg = format!("{:#}", StateLedger::load(root).unwrap_err());
        assert!(msg.contains("unsupported schema version 42"), "{msg}");

        let unsupported_mcp: toml::Table = r#"version = 42
future = ["mcp"]"#
            .parse()
            .unwrap();
        write_section(&lock, &[], Section::Mcp, &unsupported_mcp).unwrap();
        StateLedger::default().save(&lock, &[]).unwrap();
        let state = load(root, &[]).unwrap();
        assert_eq!(state.mcp.unwrap(), unsupported_mcp);
        assert!(journal::State::load(root, &[]).is_err());
    }
}
