//! Safe filesystem primitives, path containment, advisory locking, and staged operations.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::blocker::HardBlocker;

static NONCE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Advisory exclusive non-blocking project lock backed by `.agent-env.lock`.
///
/// The underlying lock file is intentionally **never unlinked** on `Drop` to prevent
/// Unix `flock` unlink/inode races across concurrent processes.
#[derive(Debug)]
pub struct ProjectLock {
    pub(crate) file: File,
    path: PathBuf,
}

impl Drop for ProjectLock {
    fn drop(&mut self) {
        // Explicitly release the flock before closing the fd; never unlink the lock file.
        let _ = self.file.unlock();
    }
}

/// Outcome of attempting to acquire the project advisory lock.
#[derive(Debug)]
pub enum LockOutcome {
    Acquired(ProjectLock),
    Blocked(HardBlocker),
}

impl ProjectLock {
    /// Path to the project lock and deployment state.
    pub const REL_PATH: &str = ".agent-env.lock";

    /// Acquires an exclusive non-blocking advisory lock on
    /// `<project_root>/.agent-env.lock`.
    pub fn try_acquire(project_root: &Path, protected: &[PathBuf]) -> Result<LockOutcome> {
        let canonical_root = canonicalize_project_root(project_root)?;
        let lock_path = canonical_root.join(Self::REL_PATH);
        if let Err(blocker) = check_containment(&lock_path, &canonical_root, protected) {
            return Ok(LockOutcome::Blocked(blocker));
        }

        // Reject symlinked lock file itself so a pre-planted symlink cannot redirect writes.
        if let Ok(meta) = fs::symlink_metadata(&lock_path)
            && meta.file_type().is_symlink()
        {
            let resolved = fs::read_link(&lock_path).unwrap_or_else(|_| lock_path.clone());
            return Ok(LockOutcome::Blocked(path_escapes_blocker(
                &lock_path, &resolved,
            )));
        }

        use rustix::fs::{Mode, OFlags, openat};

        let parent =
            crate::mcp::paths::open_parent(&canonical_root, Path::new(Self::REL_PATH), protected)?;
        let file = openat(
            &parent,
            Self::REL_PATH,
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map(File::from)
        .map_err(std::io::Error::from)
        .with_context(|| format!("opening lock file '{}'", lock_path.display()))?;

        let metadata = file
            .metadata()
            .with_context(|| format!("inspecting lock file '{}'", lock_path.display()))?;
        if !metadata.is_file() || metadata.nlink() != 1 {
            bail!(
                "invalid project root '{}': project lock must be a regular file with one link",
                lock_path.display()
            );
        }

        match file.try_lock() {
            Ok(()) => Ok(LockOutcome::Acquired(Self {
                file,
                path: lock_path,
            })),
            Err(std::fs::TryLockError::WouldBlock) => {
                Ok(LockOutcome::Blocked(HardBlocker::new(format!(
                    "project lock '{}' is held by another agent-env process",
                    lock_path.display()
                ))))
            }
            Err(std::fs::TryLockError::Error(e)) => {
                Err(e).with_context(|| format!("acquiring lock '{}'", lock_path.display()))
            }
        }
    }

    /// Returns the lock file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn project_root(&self) -> &Path {
        self.path
            .parent()
            .expect("lock path includes the project root")
    }
}

/// Operation tag for a persisted staging/backup/delete entry inside `.agents/skills/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CleanupOp {
    Tmp,
    Old,
    Del,
}

impl CleanupOp {
    /// Returns the lowercase tag used in staging directory names.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tmp => "tmp",
            Self::Old => "old",
            Self::Del => "del",
        }
    }
}

/// Persisted staging/backup/delete record stored in `StateLedger::pending_cleanup`.
///
/// Recovery derives paths strictly as direct children `<project_root>/.agents/skills/.{op}-{skill}-{nonce}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PendingCleanup {
    pub op: CleanupOp,
    pub skill: String,
    pub nonce: String,
}

impl PendingCleanup {
    /// Allocates a single [`PendingCleanup`] record with a fresh 16-char lowercase hex nonce.
    pub fn new(op: CleanupOp, skill: impl Into<String>) -> Self {
        Self {
            op,
            skill: skill.into(),
            nonce: generate_nonce_hex16(),
        }
    }

    /// Allocates a matched `(tmp, old)` pair for an atomic skill swap.
    pub fn new_pair(skill: impl Into<String>) -> (Self, Self) {
        let skill = skill.into();
        let nonce = generate_nonce_hex16();
        (
            Self {
                op: CleanupOp::Tmp,
                skill: skill.clone(),
                nonce: nonce.clone(),
            },
            Self {
                op: CleanupOp::Old,
                skill,
                nonce,
            },
        )
    }

    /// Returns the expected staging directory entry name `.{op}-{skill}-{nonce}`.
    pub fn entry_name(&self) -> String {
        format!(".{}-{}-{}", self.op.as_str(), self.skill, self.nonce)
    }

    /// Strictly validates `op`, `skill`, `nonce`, and containment under `<project_root>/.agents/skills/`.
    pub fn resolve_path(
        &self,
        project_root: &Path,
        protected: &[PathBuf],
    ) -> Result<PathBuf, HardBlocker> {
        validate_skill_name(&self.skill).map_err(|_| {
            invalid_cleanup_blocker(format!(
                "invalid skill name '{}' in cleanup record",
                self.skill
            ))
        })?;

        if !is_valid_nonce_hex16(&self.nonce) {
            return Err(invalid_cleanup_blocker(format!(
                "invalid nonce '{}' (expected 16 lowercase hex chars)",
                self.nonce
            )));
        }

        let canonical_root = canonicalize_project_root_blocker(project_root)?;
        let skills_dir = project_root.join(".agents").join("skills");
        let entry_name = self.entry_name();
        let full_path = skills_dir.join(&entry_name);

        // Verify the resolved path stays inside canonical_root/.agents/skills/ as a direct child.
        check_containment(&full_path, &canonical_root, protected)?;

        // Also ensure `.agents` or `.agents/skills` (if present) are not symlinks redirecting
        // outside `.agents/skills`.
        let expected_parent = canonical_root.join(".agents").join("skills");
        if let Ok(meta) = fs::symlink_metadata(&skills_dir) {
            if meta.file_type().is_symlink() {
                let resolved = fs::canonicalize(&skills_dir).unwrap_or_else(|_| skills_dir.clone());
                return Err(path_escapes_blocker(&full_path, &resolved));
            }
            if let Ok(canonical_skills_dir) = fs::canonicalize(&skills_dir)
                && canonical_skills_dir != expected_parent
            {
                return Err(path_escapes_blocker(&full_path, &canonical_skills_dir));
            }
        }

        Ok(full_path)
    }
}

/// Generates a 16-character lowercase hex nonce without external RNG dependencies.
pub fn generate_nonce_hex16() -> String {
    let seq = NONCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();

    let mut hasher = Sha256::new();
    hasher.update(nanos.to_le_bytes());
    hasher.update(pid.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    let digest = hasher.finalize();

    let mut out = String::with_capacity(16);
    for byte in &digest[..8] {
        out.push(hex_nibble(byte >> 4));
        out.push(hex_nibble(byte & 0x0f));
    }
    out
}

fn hex_nibble(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'a' + (n - 10)) as char,
        _ => unreachable!(),
    }
}

fn is_valid_nonce_hex16(nonce: &str) -> bool {
    nonce.len() == 16
        && nonce
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn invalid_segment_blocker(value: impl std::fmt::Display, reason: &str) -> HardBlocker {
    HardBlocker::new(format!("invalid path segment '{value}': {reason}"))
}

fn path_escapes_blocker(path: &Path, resolved_ancestor: &Path) -> HardBlocker {
    HardBlocker::new(format!(
        "path '{}' escapes project root (resolved ancestor '{}')",
        path.display(),
        resolved_ancestor.display()
    ))
}

fn path_overlaps_blocker(path: &Path, protected: &Path) -> HardBlocker {
    HardBlocker::new(format!(
        "path '{}' overlaps protected directory '{}'",
        path.display(),
        protected.display()
    ))
}

fn invalid_cleanup_blocker(reason: impl std::fmt::Display) -> HardBlocker {
    HardBlocker::new(format!("invalid pending_cleanup record: {reason}"))
}

/// Validates that a skill name is a single safe path segment.
pub fn validate_skill_name(name: &str) -> Result<(), HardBlocker> {
    if name.is_empty() {
        return Err(invalid_segment_blocker(name, "skill name cannot be empty"));
    }
    if name == "." || name == ".." {
        return Err(invalid_segment_blocker(
            name,
            "skill name cannot be '.' or '..'",
        ));
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err(invalid_segment_blocker(
            name,
            "skill name cannot contain path separators or NUL bytes",
        ));
    }
    Ok(())
}

/// Validates that a relative directory or link path contains no `..`, root, prefix, or NUL bytes.
pub fn validate_relative_path(rel: &Path) -> Result<(), HardBlocker> {
    let raw = rel.to_string_lossy();
    if raw.is_empty() {
        return Err(invalid_segment_blocker(
            &raw,
            "relative path cannot be empty",
        ));
    }
    if raw.contains('\0') {
        return Err(invalid_segment_blocker(
            &raw,
            "relative path cannot contain NUL bytes",
        ));
    }
    let mut has_normal = false;
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(invalid_segment_blocker(
                    &raw,
                    "relative path cannot contain '..', root, or prefix components",
                ));
            }
        }
    }
    if !has_normal {
        return Err(invalid_segment_blocker(
            &raw,
            "relative path must contain at least one normal segment",
        ));
    }
    Ok(())
}

/// Canonicalizes `project_root`.
pub fn canonicalize_project_root(project_root: &Path) -> Result<PathBuf> {
    fs::canonicalize(project_root)
        .map_err(|e| anyhow!("invalid project root '{}': {e}", project_root.display()))
}

fn canonicalize_project_root_blocker(project_root: &Path) -> Result<PathBuf, HardBlocker> {
    fs::canonicalize(project_root).map_err(|_| path_escapes_blocker(project_root, project_root))
}

/// Enforces the resolved-path containment invariant (02_DESIGN.md §5.1).
///
/// Walks upward from `target.parent()` using `lstat` (`symlink_metadata`) to find the
/// deepest existing ancestor on disk, canonicalizes it, and verifies:
/// 1. `target` has no `..` or NUL components.
/// 2. The resolved ancestor lies within `canonical_root`.
/// 3. The resolved target path does not overlap any path in `protected`.
pub fn check_containment(
    target: &Path,
    canonical_root: &Path,
    protected: &[PathBuf],
) -> Result<(), HardBlocker> {
    let raw = target.to_string_lossy();
    if raw.contains('\0') {
        return Err(invalid_segment_blocker(
            &raw,
            "path cannot contain NUL bytes",
        ));
    }
    if target
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(invalid_segment_blocker(
            &raw,
            "path cannot contain '..' components",
        ));
    }

    let mut tail_rev: Vec<std::ffi::OsString> = Vec::new();
    if let Some(name) = target.file_name() {
        tail_rev.push(name.to_os_string());
    }

    let mut cur = target.parent();
    let (resolved_ancestor, resolved_target) = loop {
        match cur {
            None => {
                return Err(path_escapes_blocker(target, target));
            }
            Some(ancestor) if ancestor.as_os_str().is_empty() => {
                return Err(path_escapes_blocker(target, ancestor));
            }
            Some(ancestor) => match fs::symlink_metadata(ancestor) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        match fs::canonicalize(ancestor) {
                            Ok(resolved) => {
                                let mut full = resolved.clone();
                                for seg in tail_rev.iter().rev() {
                                    full.push(seg);
                                }
                                break (resolved, full);
                            }
                            Err(_) => {
                                let link_dest = fs::read_link(ancestor)
                                    .unwrap_or_else(|_| ancestor.to_path_buf());
                                return Err(path_escapes_blocker(target, &link_dest));
                            }
                        }
                    } else {
                        let resolved = fs::canonicalize(ancestor)
                            .map_err(|_| path_escapes_blocker(target, ancestor))?;
                        let mut full = resolved.clone();
                        for seg in tail_rev.iter().rev() {
                            full.push(seg);
                        }
                        break (resolved, full);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if let Some(name) = ancestor.file_name() {
                        tail_rev.push(name.to_os_string());
                    }
                    cur = ancestor.parent();
                }
                Err(_) => {
                    return Err(path_escapes_blocker(target, ancestor));
                }
            },
        }
    };

    if !resolved_ancestor.starts_with(canonical_root) {
        return Err(path_escapes_blocker(target, &resolved_ancestor));
    }

    for prot in protected {
        let prot_resolved = canonicalize_or_lexical(prot);
        if resolved_target.starts_with(&prot_resolved)
            || prot_resolved.starts_with(&resolved_target)
        {
            return Err(path_overlaps_blocker(target, prot));
        }
    }

    Ok(())
}

/// Ensures `dir` exists as a contained real directory inside `canonical_root`,
/// verifying containment both before creation and after canonicalization.
pub fn ensure_dir_contained(
    dir: &Path,
    canonical_root: &Path,
    protected: &[PathBuf],
) -> Result<PathBuf> {
    check_containment(dir, canonical_root, protected).map_err(|b| anyhow!("{b}"))?;

    // Also check if `dir` itself already exists as a symlink before create_dir_all.
    if let Ok(meta) = fs::symlink_metadata(dir)
        && meta.file_type().is_symlink()
    {
        let resolved = fs::canonicalize(dir).map_err(|_| {
            let link = fs::read_link(dir).unwrap_or_else(|_| dir.to_path_buf());
            anyhow!("{}", path_escapes_blocker(dir, &link))
        })?;
        if !resolved.starts_with(canonical_root) {
            bail!("{}", path_escapes_blocker(dir, &resolved));
        }
    }

    fs::create_dir_all(dir).with_context(|| format!("creating directory '{}'", dir.display()))?;

    let resolved = fs::canonicalize(dir)
        .with_context(|| format!("canonicalizing directory '{}'", dir.display()))?;
    if !resolved.starts_with(canonical_root) {
        bail!("{}", path_escapes_blocker(dir, &resolved));
    }
    for prot in protected {
        let prot_resolved = canonicalize_or_lexical(prot);
        if resolved.starts_with(&prot_resolved) || prot_resolved.starts_with(&resolved) {
            bail!("{}", path_overlaps_blocker(dir, prot));
        }
    }
    Ok(resolved)
}

fn canonicalize_or_lexical(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    // Walk up to canonicalize the deepest existing ancestor for paths that do not exist yet.
    let mut tail_rev = Vec::new();
    let mut cur = Some(path);
    while let Some(p) = cur {
        if let Ok(canon) = fs::canonicalize(p) {
            let mut out = canon;
            for seg in tail_rev.iter().rev() {
                out.push(seg);
            }
            return lexical_normalize(&out);
        }
        if let Some(name) = p.file_name() {
            tail_rev.push(name.to_os_string());
        }
        cur = p.parent();
    }
    lexical_normalize(path)
}

/// Computes the relative symlink target from `link_path`'s parent directory to `canonical_skill_path`.
pub fn relative_symlink_target(link_path: &Path, canonical_skill_path: &Path) -> PathBuf {
    let from_dir = link_path.parent().unwrap_or_else(|| Path::new("."));
    lexical_relative(from_dir, canonical_skill_path)
}

/// Returns `true` iff `link_path` exists as a symlink (`lstat`) whose target resolved
/// relative to `link_path.parent()` lexical-normalizes to `<project_root>/.agents/skills/<skill>`.
pub fn is_managed_symlink(link_path: &Path, project_root: &Path, skill: &str) -> Result<bool> {
    let meta = match fs::symlink_metadata(link_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(e).with_context(|| format!("stat symlink '{}'", link_path.display()));
        }
    };
    if !meta.file_type().is_symlink() {
        return Ok(false);
    }

    let raw_target = fs::read_link(link_path)
        .with_context(|| format!("reading symlink '{}'", link_path.display()))?;
    let base_dir = link_path.parent().unwrap_or(project_root);
    let resolved = lexical_normalize(&base_dir.join(&raw_target));
    let expected = lexical_normalize(&project_root.join(".agents").join("skills").join(skill));
    if resolved == expected {
        return Ok(true);
    }
    if let Ok(canonical_root) = fs::canonicalize(project_root) {
        let canonical_expected = canonical_root.join(".agents").join("skills").join(skill);
        if resolved == canonical_expected {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Atomically writes `bytes` to `dest` via a unique sibling temp file + `sync_data` + `rename`.
pub fn atomic_write_bytes(dest: &Path, bytes: &[u8]) -> Result<()> {
    let parent = dest.parent().ok_or_else(|| {
        anyhow!(
            "invalid project root '{}': destination path has no parent directory",
            dest.display()
        )
    })?;
    let file_name = dest.file_name().and_then(|s| s.to_str()).unwrap_or("file");
    let nonce = generate_nonce_hex16();
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{nonce}", std::process::id()));

    let write_res = (|| -> Result<(), std::io::Error> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_data()?;
        drop(file);
        fs::rename(&tmp_path, dest)?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err).with_context(|| format!("atomic write to '{}'", dest.display()));
    }
    Ok(())
}

/// Copies a skill directory into `dest` using caller-allocated `tmp` and `old` staging records.
///
/// Excludes `.DS_Store` and `.git` anywhere in the tree, preserves executable bits, and swaps
/// atomically. If replacing an existing `dest` fails on the second rename (`.tmp -> dest`),
/// immediately rolls back `rename(.old -> dest)` and removes `.tmp`.
pub fn copy_skill_staged(
    project_root: &Path,
    src: &Path,
    dest: &Path,
    tmp: &PendingCleanup,
    old: &PendingCleanup,
    protected: &[PathBuf],
) -> Result<()> {
    copy_skill_staged_with_hook(project_root, src, dest, tmp, old, protected, || Ok(()))
}

/// Staged skill copy with an optional hook invoked immediately after `rename(dest -> .old)`
/// and before `rename(.tmp -> dest)` for deterministic crash-recovery testing.
#[doc(hidden)]
pub fn copy_skill_staged_with_hook<F>(
    project_root: &Path,
    src: &Path,
    dest: &Path,
    tmp: &PendingCleanup,
    old: &PendingCleanup,
    protected: &[PathBuf],
    before_second_rename: F,
) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    if tmp.op != CleanupOp::Tmp || old.op != CleanupOp::Old || tmp.skill != old.skill {
        bail!(
            "{}",
            invalid_cleanup_blocker(
                "copy_skill_staged requires matching Tmp and Old records for the same skill"
            )
        );
    }

    let canonical_root = canonicalize_project_root(project_root)?;
    let tmp_path = tmp
        .resolve_path(project_root, protected)
        .map_err(|b| anyhow!("{b}"))?;
    let old_path = old
        .resolve_path(project_root, protected)
        .map_err(|b| anyhow!("{b}"))?;
    check_containment(dest, &canonical_root, protected).map_err(|b| anyhow!("{b}"))?;

    let skills_dir = project_root.join(".agents").join("skills");
    ensure_dir_contained(&skills_dir, &canonical_root, protected)?;

    if fs::symlink_metadata(&tmp_path).is_ok() {
        let _ = fs::remove_dir_all(&tmp_path);
    }

    if let Err(err) = copy_skill_tree(src, &tmp_path) {
        let _ = fs::remove_dir_all(&tmp_path);
        return Err(err);
    }

    let dest_exists = fs::symlink_metadata(dest).is_ok();
    if dest_exists {
        fs::rename(dest, &old_path).map_err(|e| {
            let _ = fs::remove_dir_all(&tmp_path);
            anyhow::Error::new(e).context(format!(
                "moving existing '{}' to backup '{}'",
                dest.display(),
                old_path.display()
            ))
        })?;

        // Fault-injection hook runs here to simulate a crash between the two renames;
        // do NOT roll back if the hook itself triggers a synthetic crash.
        before_second_rename()?;

        if let Err(err) = fs::rename(&tmp_path, dest) {
            let _ = fs::rename(&old_path, dest);
            let _ = fs::remove_dir_all(&tmp_path);
            return Err(err).with_context(|| {
                format!(
                    "renaming staged '{}' into '{}'",
                    tmp_path.display(),
                    dest.display()
                )
            });
        }

        fs::remove_dir_all(&old_path)
            .with_context(|| format!("removing backup directory '{}'", old_path.display()))?;
    } else if let Err(err) = fs::rename(&tmp_path, dest) {
        let _ = fs::remove_dir_all(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "renaming staged '{}' into '{}'",
                tmp_path.display(),
                dest.display()
            )
        });
    }

    Ok(())
}

/// Atomically moves `dir` out of place to `del.resolve_path` and then deletes it recursively.
pub fn remove_dir_atomic(
    project_root: &Path,
    dir: &Path,
    del: &PendingCleanup,
    protected: &[PathBuf],
) -> Result<()> {
    if del.op != CleanupOp::Del {
        bail!(
            "{}",
            invalid_cleanup_blocker("remove_dir_atomic requires a Del cleanup record")
        );
    }

    let canonical_root = canonicalize_project_root(project_root)?;
    check_containment(dir, &canonical_root, protected).map_err(|b| anyhow!("{b}"))?;
    let del_path = del
        .resolve_path(project_root, protected)
        .map_err(|b| anyhow!("{b}"))?;

    let meta = match fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(e)
                .with_context(|| format!("checking directory '{}' before removal", dir.display()));
        }
    };

    if fs::symlink_metadata(&del_path).is_ok() {
        let _ = remove_any_entry(&del_path);
    }

    if meta.is_dir() {
        fs::rename(dir, &del_path).with_context(|| {
            format!(
                "moving '{}' to staging delete path '{}'",
                dir.display(),
                del_path.display()
            )
        })?;
        fs::remove_dir_all(&del_path).with_context(|| {
            format!("removing staged delete directory '{}'", del_path.display())
        })?;
    } else {
        fs::remove_file(dir)
            .with_context(|| format!("removing file/symlink '{}'", dir.display()))?;
    }

    Ok(())
}

/// Validates **every** [`PendingCleanup`] record via `resolve_path` before deleting anything.
///
/// Returns `Ok(Some(blocker))` if any record is invalid, leaving all entries untouched on disk.
pub fn cleanup_recorded_entries(
    project_root: &Path,
    records: &[PendingCleanup],
    protected: &[PathBuf],
) -> Result<Option<HardBlocker>> {
    let mut resolved_targets = Vec::with_capacity(records.len());
    for record in records {
        match record.resolve_path(project_root, protected) {
            Ok(path) => resolved_targets.push(path),
            Err(blocker) => return Ok(Some(blocker)),
        }
    }

    for path in resolved_targets {
        match fs::symlink_metadata(&path) {
            Ok(_) => remove_any_entry(&path)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("inspecting cleanup entry '{}'", path.display()));
            }
        }
    }

    Ok(None)
}

fn remove_any_entry(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path).with_context(|| format!("stat '{}'", path.display()))?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path)
            .with_context(|| format!("removing directory '{}'", path.display()))?;
    } else {
        fs::remove_file(path).with_context(|| format!("removing entry '{}'", path.display()))?;
    }
    Ok(())
}

fn copy_skill_tree(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).with_context(|| format!("creating staging dir '{}'", dst.display()))?;

    let mut iter = WalkDir::new(src).follow_links(false).into_iter();
    while let Some(entry_res) = iter.next() {
        let entry =
            entry_res.with_context(|| format!("walking skill source '{}'", src.display()))?;

        let name = entry.file_name().to_string_lossy();
        if entry.depth() > 0 && (name == ".DS_Store" || name == ".git") {
            if entry.file_type().is_dir() {
                iter.skip_current_dir();
            }
            continue;
        }

        if entry.depth() == 0 {
            continue;
        }

        let rel = entry
            .path()
            .strip_prefix(src)
            .context("stripping skill source prefix")?;
        let target = dst.join(rel);

        let ftype = entry.file_type();
        if ftype.is_dir() {
            fs::create_dir_all(&target)
                .with_context(|| format!("creating directory '{}'", target.display()))?;
        } else if ftype.is_symlink() {
            let link_target = fs::read_link(entry.path())
                .with_context(|| format!("reading symlink '{}'", entry.path().display()))?;
            symlink(&link_target, &target)
                .with_context(|| format!("creating symlink '{}'", target.display()))?;
        } else if ftype.is_file() {
            fs::copy(entry.path(), &target).with_context(|| {
                format!(
                    "copying '{}' to '{}'",
                    entry.path().display(),
                    target.display()
                )
            })?;
            let src_meta = fs::symlink_metadata(entry.path())
                .with_context(|| format!("reading metadata '{}'", entry.path().display()))?;
            let mode = if src_meta.permissions().mode() & 0o111 != 0 {
                0o755
            } else {
                0o644
            };
            fs::set_permissions(&target, fs::Permissions::from_mode(mode))
                .with_context(|| format!("setting permissions on '{}'", target.display()))?;
        }
    }

    Ok(())
}

/// Lexically normalizes `.` and `..` components without touching the filesystem.
pub fn lexical_normalize(path: &Path) -> PathBuf {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(Component::Normal(_)) => {
                    parts.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => parts.push(comp),
            },
            _ => parts.push(comp),
        }
    }
    if parts.is_empty() {
        PathBuf::from(".")
    } else {
        parts.iter().collect()
    }
}

fn lexical_relative(from_dir: &Path, to_path: &Path) -> PathBuf {
    let from_norm = lexical_normalize(from_dir);
    let to_norm = lexical_normalize(to_path);

    let from_comps: Vec<_> = from_norm.components().collect();
    let to_comps: Vec<_> = to_norm.components().collect();

    let mut common = 0;
    while common < from_comps.len()
        && common < to_comps.len()
        && from_comps[common] == to_comps[common]
    {
        common += 1;
    }

    let mut out = PathBuf::new();
    for comp in &from_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            out.push("..");
        }
    }
    for comp in &to_comps[common..] {
        out.push(comp.as_os_str());
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};

    use tempfile::TempDir;

    use super::{
        CleanupOp, LockOutcome, PendingCleanup, ProjectLock, atomic_write_bytes,
        canonicalize_project_root, check_containment, cleanup_recorded_entries, copy_skill_staged,
        is_managed_symlink, relative_symlink_target, remove_dir_atomic, validate_relative_path,
        validate_skill_name,
    };

    #[test]
    fn skill_name_and_relative_path_validation_rejects_traversal() {
        assert!(validate_skill_name("rust-review").is_ok());
        assert!(
            validate_skill_name("")
                .unwrap_err()
                .to_string()
                .contains("invalid path segment")
        );
        assert!(
            validate_skill_name("..")
                .unwrap_err()
                .to_string()
                .contains("invalid path segment")
        );
        assert!(
            validate_skill_name("a/b")
                .unwrap_err()
                .to_string()
                .contains("invalid path segment")
        );
        assert!(
            validate_skill_name("a\\b")
                .unwrap_err()
                .to_string()
                .contains("invalid path segment")
        );

        assert!(validate_relative_path(Path::new(".codex/skills")).is_ok());
        assert!(
            validate_relative_path(Path::new("../outside"))
                .unwrap_err()
                .to_string()
                .contains("invalid path segment")
        );
        assert!(
            validate_relative_path(Path::new("/abs/path"))
                .unwrap_err()
                .to_string()
                .contains("invalid path segment")
        );
    }

    #[test]
    fn containment_rejects_symlink_escape_and_protected_overlap() {
        let tmp = TempDir::new().unwrap();
        let outside = tmp.path().join("outside");
        let protected_sm = tmp.path().join("home/.skills-manager");
        let project = tmp.path().join("project");
        fs::create_dir_all(&outside).unwrap();
        fs::create_dir_all(&protected_sm).unwrap();
        fs::create_dir_all(project.join(".codex")).unwrap();

        let canonical_root = canonicalize_project_root(&project).unwrap();
        let protected = vec![fs::canonicalize(&protected_sm).unwrap()];

        // Symlinked .codex/skills -> ../outside escapes project root.
        symlink(&outside, project.join(".codex/skills")).unwrap();
        let escaped = project.join(".codex/skills/my-skill");
        let err = check_containment(&escaped, &canonical_root, &protected).unwrap_err();
        assert!(err.to_string().contains("escapes project root"));

        // Contained path passes.
        let safe = project.join(".agents/skills/my-skill");
        assert!(check_containment(&safe, &canonical_root, &protected).is_ok());

        // Symlink into protected directory overlaps protected path.
        symlink(&protected_sm, project.join("prot_link")).unwrap();
        let err = check_containment(
            &project.join("prot_link/skill-a"),
            &canonical_root,
            &protected,
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("escapes project root") || msg.contains("overlaps protected directory"),
            "{msg}"
        );

        // Direct overlap with protected path inside project root is caught as overlap.
        let inner_prot = project.join(".skills-manager");
        fs::create_dir_all(&inner_prot).unwrap();
        let inner_prot_canon = fs::canonicalize(&inner_prot).unwrap();
        let err = check_containment(
            &project.join(".skills-manager/db"),
            &canonical_root,
            &[inner_prot_canon],
        )
        .unwrap_err();
        assert!(err.to_string().contains("overlaps protected directory"));
    }

    #[test]
    fn project_lock_contends_with_would_block_and_persists_file() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("proj");
        fs::create_dir_all(&project).unwrap();

        let LockOutcome::Acquired(lock1) = ProjectLock::try_acquire(&project, &[]).unwrap() else {
            panic!("expected lock acquisition");
        };
        let lock_path = lock1.path().to_path_buf();
        assert_eq!(
            lock_path,
            project.canonicalize().unwrap().join(".agent-env.lock")
        );
        assert!(lock_path.is_file());
        assert!(!project.join(".agents").exists());

        let LockOutcome::Blocked(blocker) = ProjectLock::try_acquire(&project, &[]).unwrap() else {
            panic!("expected lock contention blocker");
        };
        assert!(
            blocker
                .to_string()
                .contains("is held by another agent-env process")
        );

        drop(lock1);
        // Lock file remains on disk after drop to avoid flock inode race.
        assert!(lock_path.exists());

        // Re-acquiring succeeds once dropped.
        assert!(matches!(
            ProjectLock::try_acquire(&project, &[]).unwrap(),
            LockOutcome::Acquired(_)
        ));
    }

    #[test]
    fn relative_symlink_and_ownership_work_when_dangling() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("proj");
        fs::create_dir_all(project.join(".codex/skills")).unwrap();

        let link_path = project.join(".codex/skills/rust-review");
        let canonical_skill = project.join(".agents/skills/rust-review");
        let rel = relative_symlink_target(&link_path, &canonical_skill);
        assert_eq!(rel, PathBuf::from("../../.agents/skills/rust-review"));

        // Create symlink even though target does not exist (dangling).
        symlink(&rel, &link_path).unwrap();
        assert!(is_managed_symlink(&link_path, &project, "rust-review").unwrap());

        // Foreign symlink is not managed.
        let foreign = project.join(".codex/skills/other");
        symlink("../elsewhere/other", &foreign).unwrap();
        assert!(!is_managed_symlink(&foreign, &project, "other").unwrap());
    }

    #[test]
    fn staged_copy_excludes_git_ds_store_preserves_exec_and_rolls_back_on_second_rename_failure() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("proj");
        let src = tmp.path().join("central/my-skill");
        fs::create_dir_all(src.join(".git/objects")).unwrap();
        fs::write(src.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(src.join(".DS_Store"), "junk").unwrap();
        fs::write(src.join("SKILL.md"), "# My Skill\n").unwrap();
        let script = src.join("run.sh");
        fs::write(&script, "#!/bin/sh\necho hi\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        fs::create_dir_all(project.join(".agents/skills")).unwrap();
        let dest = project.join(".agents/skills/my-skill");

        let (rec_tmp, rec_old) = PendingCleanup::new_pair("my-skill");
        copy_skill_staged(&project, &src, &dest, &rec_tmp, &rec_old, &[]).unwrap();

        assert!(dest.join("SKILL.md").exists());
        assert!(!dest.join(".git").exists());
        assert!(!dest.join(".DS_Store").exists());
        let mode = fs::metadata(dest.join("run.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(mode & 0o111, 0);

        // Simulate second rename failure: place a directory at `dest` via hook? Actually if we
        // recreate `dest` inside the hook after `.old` moved away, `fs::rename(tmp, dest)` fails
        // synchronously (cannot rename dir over non-empty dir) and must roll back `.old -> dest`.
        // Wait: if `dest` is recreated inside hook, `.old -> dest` rollback would also hit `dest`!
        // Instead, make `dest` a read-only file? No, on Unix `rename(dir, file)` fails with ENOTDIR,
        // wait — if `dest` didn't exist at rollback, rollback succeeds if `tmp` failure was caused by
        // removing `tmp` before the second rename!
        fs::write(dest.join("existing.txt"), "keep-me").unwrap();
        let (rec_tmp2, rec_old2) = PendingCleanup::new_pair("my-skill");
        let tmp_path2 = rec_tmp2.resolve_path(&project, &[]).unwrap();
        let old_path2 = rec_old2.resolve_path(&project, &[]).unwrap();
        let err = super::copy_skill_staged_with_hook(
            &project,
            &src,
            &dest,
            &rec_tmp2,
            &rec_old2,
            &[],
            || {
                // Remove tmp_path2 before second rename so rename(tmp, dest) fails with ENOENT,
                // triggering immediate rollback rename(old -> dest).
                fs::remove_dir_all(&tmp_path2).unwrap();
                Ok(())
            },
        )
        .unwrap_err();
        assert!(err.downcast_ref::<std::io::Error>().is_some());
        assert!(dest.join("existing.txt").exists());
        assert!(!old_path2.exists());
        assert!(!tmp_path2.exists());
    }

    #[test]
    fn remove_dir_atomic_and_cleanup_recorded_entries_validate_before_deleting() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("proj");
        let docs = project.join("docs");
        let target = project.join(".agents/skills/stale-skill");
        let valid_tmp = project.join(".agents/skills/.tmp-stale-skill-0123456789abcdef");
        let notes = project.join(".agents/skills/.old-review-notes");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(&valid_tmp).unwrap();
        fs::create_dir_all(&notes).unwrap();
        fs::write(docs.join("keep.md"), "important").unwrap();
        fs::write(target.join("SKILL.md"), "stale").unwrap();
        fs::write(notes.join("SKILL.md"), "user notes").unwrap();

        // Malformed record must abort BEFORE deleting valid_tmp or anything else.
        let bad_records = vec![
            PendingCleanup {
                op: CleanupOp::Tmp,
                skill: "stale-skill".to_string(),
                nonce: "0123456789abcdef".to_string(),
            },
            PendingCleanup {
                op: CleanupOp::Del,
                skill: "../../docs".to_string(),
                nonce: "0123456789abcdef".to_string(),
            },
        ];
        let blocker = cleanup_recorded_entries(&project, &bad_records, &[])
            .unwrap()
            .expect("expected invalid cleanup record blocker");
        assert!(
            blocker
                .to_string()
                .contains("invalid pending_cleanup record")
        );
        assert!(valid_tmp.exists());
        assert!(docs.join("keep.md").exists());

        // Valid cleanup deletes only the recorded entry and preserves .old-review-notes.
        assert_eq!(
            cleanup_recorded_entries(&project, &bad_records[..1], &[]).unwrap(),
            None
        );
        assert!(!valid_tmp.exists());
        assert!(notes.join("SKILL.md").exists());

        // Atomic removal works.
        let del = PendingCleanup::new(CleanupOp::Del, "stale-skill");
        remove_dir_atomic(&project, &target, &del, &[]).unwrap();
        assert!(!target.exists());

        // Atomic write works.
        let file_dest = project.join(".agents/test.json");
        atomic_write_bytes(&file_dest, b"{}\n").unwrap();
        assert_eq!(fs::read(&file_dest).unwrap(), b"{}\n");
    }
}
