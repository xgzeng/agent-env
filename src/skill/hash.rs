//! Deterministic SHA-256 skill directory hashing and embedded `.git` detection.

use std::collections::HashSet;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

enum EntryKind {
    File { exec: bool, abs_path: PathBuf },
    Symlink { target: Vec<u8> },
    EmptyDir,
}

/// Computes the deterministic SHA-256 content hash of a skill directory (`"sha256:<64-lower-hex>"`).
///
/// Follows `02_DESIGN.md §3.5`:
/// - Walks without following symlinks (`lstat`).
/// - Skips `.DS_Store` and `.git` anywhere in the tree.
/// - Sorts relative `/`-separated UTF-8 paths in strict byte-lexicographic order.
/// - Hashes framed records (`F\0` for regular files with exec bit + BE length + bytes,
///   `L\0` for symlinks with target bytes, `D\0` for empty subdirectories).
pub fn hash_skill_dir(dir: &Path) -> Result<String> {
    let mut file_or_link_entries: Vec<(String, EntryKind)> = Vec::new();
    let mut dirs: Vec<String> = Vec::new();
    let mut non_empty_dirs: HashSet<String> = HashSet::new();

    let mut iter = WalkDir::new(dir).follow_links(false).into_iter();
    while let Some(entry_res) = iter.next() {
        let entry =
            entry_res.with_context(|| format!("walking skill directory '{}'", dir.display()))?;

        if entry.depth() == 0 {
            continue;
        }

        let fname = entry.file_name().to_string_lossy();
        if fname == ".DS_Store" || fname == ".git" {
            if entry.file_type().is_dir() {
                iter.skip_current_dir();
            }
            continue;
        }

        let rel = entry
            .path()
            .strip_prefix(dir)
            .context("stripping dir prefix")?;
        let rel_posix = to_posix_utf8(rel, entry.path())?;

        mark_ancestors_non_empty(&rel_posix, &mut non_empty_dirs);

        let ftype = entry.file_type();
        if ftype.is_dir() {
            dirs.push(rel_posix);
        } else if ftype.is_symlink() {
            let link_target = fs::read_link(entry.path())
                .with_context(|| format!("reading symlink '{}'", entry.path().display()))?;
            file_or_link_entries.push((
                rel_posix,
                EntryKind::Symlink {
                    target: link_target.as_os_str().as_bytes().to_vec(),
                },
            ));
        } else if ftype.is_file() {
            let meta = fs::symlink_metadata(entry.path())
                .with_context(|| format!("reading metadata '{}'", entry.path().display()))?;
            let exec = meta.permissions().mode() & 0o111 != 0;
            file_or_link_entries.push((
                rel_posix,
                EntryKind::File {
                    exec,
                    abs_path: entry.into_path(),
                },
            ));
        }
    }

    for d in dirs {
        if !non_empty_dirs.contains(&d) {
            file_or_link_entries.push((d, EntryKind::EmptyDir));
        }
    }

    file_or_link_entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

    let mut hasher = Sha256::new();
    for (rel_path, kind) in file_or_link_entries {
        match kind {
            EntryKind::File { exec, abs_path } => {
                let bytes = fs::read(&abs_path)
                    .with_context(|| format!("reading file '{}'", abs_path.display()))?;
                hasher.update(b"F\0");
                hasher.update(rel_path.as_bytes());
                hasher.update(b"\0");
                hasher.update(if exec { b"1\0" } else { b"0\0" });
                hasher.update((bytes.len() as u64).to_be_bytes());
                hasher.update(&bytes);
            }
            EntryKind::Symlink { target } => {
                hasher.update(b"L\0");
                hasher.update(rel_path.as_bytes());
                hasher.update(b"\0");
                hasher.update((target.len() as u64).to_be_bytes());
                hasher.update(&target);
            }
            EntryKind::EmptyDir => {
                hasher.update(b"D\0");
                hasher.update(rel_path.as_bytes());
                hasher.update(b"\0");
            }
        }
    }

    Ok(format!(
        "sha256:{}",
        crate::to_lower_hex(&hasher.finalize())
    ))
}

/// Independently walks `dir` (`follow_links(false)`) looking for any `.git` directory or file.
pub fn find_embedded_git(dir: &Path) -> Result<Option<PathBuf>> {
    if fs::symlink_metadata(dir).is_err() {
        return Ok(None);
    }

    let iter = WalkDir::new(dir)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter();
    for entry_res in iter {
        let entry =
            entry_res.with_context(|| format!("scanning '{}' for embedded .git", dir.display()))?;
        if entry.depth() > 0 && entry.file_name() == ".git" {
            return Ok(Some(entry.into_path()));
        }
    }
    Ok(None)
}

fn mark_ancestors_non_empty(rel_posix: &str, non_empty_dirs: &mut HashSet<String>) {
    let mut cur = rel_posix;
    while let Some((parent, _)) = cur.rsplit_once('/') {
        non_empty_dirs.insert(parent.to_string());
        cur = parent;
    }
}

fn to_posix_utf8(rel: &Path, full: &Path) -> Result<String> {
    let mut parts = Vec::new();
    for comp in rel.components() {
        if let Component::Normal(seg) = comp {
            let s = seg
                .to_str()
                .ok_or_else(|| anyhow!("non-UTF-8 path in skill directory '{}'", full.display()))?;
            parts.push(s);
        }
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use tempfile::TempDir;

    use super::{find_embedded_git, hash_skill_dir};

    #[test]
    fn hash_is_deterministic_excludes_git_and_ds_store_and_tracks_exec_bit() {
        let tmp = TempDir::new().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        fs::create_dir_all(a.join("scripts")).unwrap();
        fs::create_dir_all(b.join("scripts")).unwrap();
        fs::create_dir_all(b.join(".git/objects")).unwrap();

        fs::write(a.join("SKILL.md"), "# Skill\n").unwrap();
        fs::write(b.join("SKILL.md"), "# Skill\n").unwrap();
        fs::write(b.join(".DS_Store"), "junk").unwrap();
        fs::write(b.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();

        let sa = a.join("scripts/run.sh");
        let sb = b.join("scripts/run.sh");
        fs::write(&sa, "#!/bin/sh\necho ok\n").unwrap();
        fs::write(&sb, "#!/bin/sh\necho ok\n").unwrap();
        fs::set_permissions(&sa, fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(&sb, fs::Permissions::from_mode(0o644)).unwrap();

        let h1 = hash_skill_dir(&a).unwrap();
        let h2 = hash_skill_dir(&b).unwrap();
        assert!(h1.starts_with("sha256:"));
        assert_eq!(h1.len(), 7 + 64);
        assert_eq!(h1, h2);

        // Flipping executable bit changes hash.
        fs::set_permissions(&sb, fs::Permissions::from_mode(0o755)).unwrap();
        let h3 = hash_skill_dir(&b).unwrap();
        assert_ne!(h1, h3);

        // Symlink inside skill package affects hash deterministically without following target.
        symlink("SKILL.md", a.join("link.md")).unwrap();
        let h4 = hash_skill_dir(&a).unwrap();
        assert_ne!(h1, h4);
    }

    #[test]
    fn find_embedded_git_detects_dir_and_worktree_gitfile() {
        let tmp = TempDir::new().unwrap();
        let skill = tmp.path().join("skill");
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), "# Clean\n").unwrap();
        assert_eq!(find_embedded_git(&skill).unwrap(), None);

        // Worktree gitfile at nested path
        fs::create_dir_all(skill.join("sub")).unwrap();
        let gitfile = skill.join("sub/.git");
        fs::write(&gitfile, "gitdir: /somewhere/else\n").unwrap();
        assert_eq!(find_embedded_git(&skill).unwrap(), Some(gitfile));
    }
}
