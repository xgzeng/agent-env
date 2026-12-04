//! Deterministic SHA-256 directory hashing, embedded `.git` detection, and `SKILL.md` parser.

use std::collections::HashSet;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::error::AppError;

/// Parsed `SKILL.md` metadata and markdown body for TUI preview.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillDoc {
    pub exists: bool,
    pub frontmatter: Vec<(String, String)>,
    pub body: String,
}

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
pub fn hash_skill_dir(dir: &Path) -> Result<String, AppError> {
    let mut file_or_link_entries: Vec<(String, EntryKind)> = Vec::new();
    let mut dirs: Vec<String> = Vec::new();
    let mut non_empty_dirs: HashSet<String> = HashSet::new();

    let mut iter = WalkDir::new(dir).follow_links(false).into_iter();
    while let Some(entry_res) = iter.next() {
        let entry = entry_res.map_err(|e| {
            let io_err = e
                .into_io_error()
                .unwrap_or_else(|| std::io::Error::other("walkdir failure"));
            AppError::io(format!("walking skill directory '{}'", dir.display()), io_err)
        })?;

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
            .map_err(|e| AppError::io("stripping dir prefix", std::io::Error::other(e)))?;
        let rel_posix = to_posix_utf8(rel, entry.path())?;

        mark_ancestors_non_empty(&rel_posix, &mut non_empty_dirs);

        let ftype = entry.file_type();
        if ftype.is_dir() {
            dirs.push(rel_posix);
        } else if ftype.is_symlink() {
            let link_target = fs::read_link(entry.path()).map_err(|e| {
                AppError::io(format!("reading symlink '{}'", entry.path().display()), e)
            })?;
            file_or_link_entries.push((
                rel_posix,
                EntryKind::Symlink {
                    target: link_target.as_os_str().as_bytes().to_vec(),
                },
            ));
        } else if ftype.is_file() {
            let meta = fs::symlink_metadata(entry.path()).map_err(|e| {
                AppError::io(format!("reading metadata '{}'", entry.path().display()), e)
            })?;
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
                let bytes = fs::read(&abs_path).map_err(|e| {
                    AppError::io(format!("reading file '{}'", abs_path.display()), e)
                })?;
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

    Ok(format!("sha256:{}", to_lower_hex(&hasher.finalize())))
}

/// Independently walks `dir` (`follow_links(false)`) looking for any `.git` directory or file.
pub fn find_embedded_git(dir: &Path) -> Result<Option<PathBuf>, AppError> {
    if fs::symlink_metadata(dir).is_err() {
        return Ok(None);
    }

    let mut found: Vec<PathBuf> = Vec::new();
    let iter = WalkDir::new(dir)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter();
    for entry_res in iter {
        let entry = entry_res.map_err(|e| {
            let io_err = e
                .into_io_error()
                .unwrap_or_else(|| std::io::Error::other("walkdir failure"));
            AppError::io(
                format!("scanning '{}' for embedded .git", dir.display()),
                io_err,
            )
        })?;
        if entry.depth() > 0 && entry.file_name() == ".git" {
            found.push(entry.into_path());
            return Ok(found.into_iter().next());
        }
    }
    Ok(None)
}

/// Parses `<dir>/SKILL.md` into YAML frontmatter key/value pairs and markdown body.
pub fn parse_skill_md(dir: &Path) -> SkillDoc {
    let path = dir.join("SKILL.md");
    let Ok(raw) = fs::read_to_string(&path) else {
        return SkillDoc::default();
    };
    parse_skill_md_str(&raw)
}

/// Parses a `SKILL.md` string into frontmatter key/value pairs and markdown body.
pub fn parse_skill_md_str(raw: &str) -> SkillDoc {
    let normalized = raw.replace("\r\n", "\n");
    let mut lines = normalized.split('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return SkillDoc {
            exists: true,
            frontmatter: Vec::new(),
            body: normalized,
        };
    }

    let mut fm_lines = Vec::new();
    let mut closed = false;
    let mut body_lines = Vec::new();
    for line in lines {
        if !closed && line.trim_end() == "---" {
            closed = true;
            continue;
        }
        if closed {
            body_lines.push(line);
        } else {
            fm_lines.push(line);
        }
    }

    if !closed {
        return SkillDoc {
            exists: true,
            frontmatter: Vec::new(),
            body: normalized,
        };
    }

    let mut frontmatter: Vec<(String, String)> = Vec::new();
    for line in fm_lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once(':')
            && !line.starts_with(' ')
            && !line.starts_with('\t')
        {
            let key = k.trim().to_string();
            let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
            frontmatter.push((key, val));
        } else if let Some((_, last_val)) = frontmatter.last_mut() {
            if !last_val.is_empty() {
                last_val.push(' ');
            }
            last_val.push_str(trimmed);
        }
    }

    let body = body_lines.join("\n").trim_start_matches('\n').to_string();
    SkillDoc {
        exists: true,
        frontmatter,
        body,
    }
}

fn mark_ancestors_non_empty(rel_posix: &str, non_empty_dirs: &mut HashSet<String>) {
    let mut cur = rel_posix;
    while let Some((parent, _)) = cur.rsplit_once('/') {
        non_empty_dirs.insert(parent.to_string());
        cur = parent;
    }
}

fn to_posix_utf8(rel: &Path, full: &Path) -> Result<String, AppError> {
    let mut parts = Vec::new();
    for comp in rel.components() {
        if let Component::Normal(seg) = comp {
            let s = seg.to_str().ok_or_else(|| {
                AppError::io(
                    format!("non-UTF-8 path in skill directory '{}'", full.display()),
                    std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid UTF-8 path"),
                )
            })?;
            parts.push(s);
        }
    }
    Ok(parts.join("/"))
}

pub(crate) fn to_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use tempfile::TempDir;

    use super::{find_embedded_git, hash_skill_dir, parse_skill_md, parse_skill_md_str};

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

    #[test]
    fn parse_skill_md_extracts_frontmatter_and_body() {
        let tmp = TempDir::new().unwrap();
        assert!(!parse_skill_md(tmp.path()).exists);

        let raw = "---\nname: rust-review\ndescription: \"Review Rust code\"\n---\n\n# Heading\nBody text.\n";
        let doc = parse_skill_md_str(raw);
        assert!(doc.exists);
        assert_eq!(
            doc.frontmatter,
            vec![
                ("name".to_string(), "rust-review".to_string()),
                ("description".to_string(), "Review Rust code".to_string()),
            ]
        );
        assert_eq!(doc.body, "# Heading\nBody text.\n");
    }
}
