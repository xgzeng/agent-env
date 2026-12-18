//! Safe filesystem primitives, path containment, advisory locking, and staged operations.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};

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

        let parent = crate::project::paths::open_parent(
            &canonical_root,
            Path::new(Self::REL_PATH),
            protected,
        )?;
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

    crate::hash::to_lower_hex(&digest[..8])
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

/// Validates that a skill name is a single safe path segment.
pub fn validate_skill_name(name: &str) -> Result<(), HardBlocker> {
    if name.starts_with(".agent-env-") {
        return Err(invalid_segment_blocker(name, "reserved staging prefix"));
    }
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
                    let resolved = if meta.file_type().is_symlink() {
                        fs::canonicalize(ancestor).map_err(|_| {
                            let link_dest =
                                fs::read_link(ancestor).unwrap_or_else(|_| ancestor.to_path_buf());
                            path_escapes_blocker(target, &link_dest)
                        })?
                    } else {
                        fs::canonicalize(ancestor)
                            .map_err(|_| path_escapes_blocker(target, ancestor))?
                    };
                    let mut full = resolved.clone();
                    for seg in tail_rev.iter().rev() {
                        full.push(seg);
                    }
                    break (resolved, full);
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

    check_protected_overlap(target, &resolved_target, protected)?;

    Ok(())
}

fn check_protected_overlap(
    target: &Path,
    resolved_target: &Path,
    protected: &[PathBuf],
) -> std::result::Result<(), HardBlocker> {
    for prot in protected {
        let prot_resolved = canonicalize_or_lexical(prot);
        if resolved_target.starts_with(&prot_resolved) || prot_resolved.starts_with(resolved_target)
        {
            return Err(path_overlaps_blocker(target, prot));
        }
    }
    Ok(())
}

/// Checks that if `target` itself is a symlink, its resolved destination stays inside `canonical_root`.
pub(crate) fn check_target_not_escaping_symlink(
    target: &Path,
    canonical_root: &Path,
) -> Result<()> {
    if let Ok(meta) = fs::symlink_metadata(target)
        && meta.file_type().is_symlink()
    {
        let resolved = fs::canonicalize(target).map_err(|_| {
            let link = fs::read_link(target).unwrap_or_else(|_| target.to_path_buf());
            anyhow!("{}", path_escapes_blocker(target, &link))
        })?;
        if !resolved.starts_with(canonical_root) {
            bail!("{}", path_escapes_blocker(target, &resolved));
        }
    }
    Ok(())
}

/// Fsyncs a directory so renames and creations inside it are durable.
pub(crate) fn sync_directory(path: &Path) -> Result<()> {
    File::open(path)
        .and_then(|file| file.sync_all())
        .with_context(|| format!("syncing directory '{}'", path.display()))
}

/// Ensures `dir` exists as a contained real directory inside `canonical_root`,
/// verifying containment both before creation and after canonicalization.
pub fn ensure_dir_contained(
    dir: &Path,
    canonical_root: &Path,
    protected: &[PathBuf],
) -> Result<PathBuf> {
    check_containment(dir, canonical_root, protected).map_err(|b| anyhow!("{b}"))?;
    check_target_not_escaping_symlink(dir, canonical_root)?;

    fs::create_dir_all(dir).with_context(|| format!("creating directory '{}'", dir.display()))?;

    let resolved = fs::canonicalize(dir)
        .with_context(|| format!("canonicalizing directory '{}'", dir.display()))?;
    if !resolved.starts_with(canonical_root) {
        bail!("{}", path_escapes_blocker(dir, &resolved));
    }
    check_protected_overlap(dir, &resolved, protected).map_err(|b| anyhow!("{b}"))?;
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

fn staging_path(dest: &Path, operation: &str) -> Result<PathBuf> {
    let name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow!("invalid skill destination"))?;
    validate_skill_name(name).map_err(|b| anyhow!("{b}"))?;
    Ok(dest.with_file_name(format!(
        ".agent-env-{operation}-{name}-{}",
        generate_nonce_hex16()
    )))
}

/// Copies into a private staging directory and rolls back a failed swap.
pub fn copy_skill_staged(
    project_root: &Path,
    src: &Path,
    dest: &Path,
    protected: &[PathBuf],
) -> Result<()> {
    copy_skill_staged_with_hook(project_root, src, dest, protected, || Ok(()))
}

/// Staged skill copy with an optional hook invoked immediately after `rename(dest -> .old)`
/// and before `rename(.tmp -> dest)` for deterministic crash-recovery testing.
#[doc(hidden)]
pub fn copy_skill_staged_with_hook<F>(
    project_root: &Path,
    src: &Path,
    dest: &Path,
    protected: &[PathBuf],
    before_second_rename: F,
) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    let canonical_root = canonicalize_project_root(project_root)?;
    let tmp_path = staging_path(dest, "tmp")?;
    let old_path = staging_path(dest, "old")?;
    check_containment(dest, &canonical_root, protected).map_err(|b| anyhow!("{b}"))?;

    let skills_dir = project_root.join(".agents").join("skills");
    ensure_dir_contained(&skills_dir, &canonical_root, protected)?;

    fs::create_dir(&tmp_path)?;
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

/// Atomically moves `dir` out of place to a reserved sibling and then deletes it recursively.
pub fn remove_dir_atomic(project_root: &Path, dir: &Path, protected: &[PathBuf]) -> Result<()> {
    let canonical_root = canonicalize_project_root(project_root)?;
    check_containment(dir, &canonical_root, protected).map_err(|b| anyhow!("{b}"))?;
    let del_path = staging_path(dir, "del")?;
    let meta = match fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(e)
                .with_context(|| format!("checking directory '{}' before removal", dir.display()));
        }
    };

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

/// Sweep only reserved directories under the real project skills directory.
pub(crate) fn sweep_skills(lock: &ProjectLock, protected: &[PathBuf]) -> Result<()> {
    let root = lock.project_root();
    let mut dir = root.to_path_buf();
    for component in [".agents", "skills"] {
        dir.push(component);
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() => (),
            Ok(_) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err.into()),
        }
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(b".agent-env-")
            && entry.file_type()?.is_dir()
        {
            check_containment(&entry.path(), root, protected).map_err(|b| anyhow!("{b}"))?;
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

pub(crate) fn remove_any_entry(path: &Path) -> Result<()> {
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
        LockOutcome, ProjectLock, canonicalize_project_root, check_containment, copy_skill_staged,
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

        copy_skill_staged(&project, &src, &dest, &[]).unwrap();
        assert!(dest.join("SKILL.md").exists());
        assert!(!dest.join(".git").exists());
        assert!(!dest.join(".DS_Store").exists());
        let mode = fs::metadata(dest.join("run.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(mode & 0o111, 0);

        fs::write(dest.join("existing.txt"), "keep-me").unwrap();
        let err = super::copy_skill_staged_with_hook(&project, &src, &dest, &[], || {
            let tmp = fs::read_dir(dest.parent().unwrap())
                .unwrap()
                .flatten()
                .find(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with(".agent-env-tmp-")
                })
                .unwrap();
            fs::remove_dir_all(tmp.path())?;
            Ok(())
        })
        .unwrap_err();
        assert!(err.downcast_ref::<std::io::Error>().is_some());
        assert!(dest.join("existing.txt").exists());
    }
    #[test]
    fn sweep_preserves_symlinks_and_user_directories() {
        let project = TempDir::new().unwrap();
        let root = project.path();
        let dir = root.join(".agents/skills");
        let user = dir.join(".old-review-notes");
        fs::create_dir_all(&user).unwrap();
        let stage = dir.join(".agent-env-old-test");
        fs::create_dir(&stage).unwrap();
        let link = dir.join(".agent-env-tmp-link");
        std::os::unix::fs::symlink(&user, &link).unwrap();
        let LockOutcome::Acquired(lock) = ProjectLock::try_acquire(root, &[]).unwrap() else {
            panic!("fixture lock blocked")
        };
        super::sweep_skills(&lock, &[]).unwrap();
        assert!(!stage.exists() && link.is_symlink() && user.exists());
        remove_dir_atomic(root, &user, &[]).unwrap();
        assert!(!user.exists());
    }
}
