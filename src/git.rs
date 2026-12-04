//! Read-only Git awareness inspection and marker-fenced `.gitignore` management.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{AppError, HardBlocker};
use crate::fs_ops::{atomic_write_bytes, canonicalize_project_root, check_containment};
use crate::ledger::StateLedger;

pub const GITIGNORE_START_MARKER: &str = "# >>> skills-companion managed (do not edit) >>>";
pub const GITIGNORE_END_MARKER: &str = "# <<< skills-companion managed <<<";

/// Git tracking and ignore classification for project-managed skill paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitAwareness {
    NotARepo,
    NoManagedSkills,
    Ignored,
    Tracked,
    UntrackedOrMixed { untracked: usize, tracked: usize },
}

/// Outcome returned by [`sync_gitignore`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitignoreOutcome {
    pub changed: bool,
    pub removed_block: bool,
    pub tracked_paths: Vec<String>,
}

/// Inspects Git index and ignore status for `managed_paths` without modifying the repo or index.
pub fn inspect_git_awareness(project_root: &Path, managed_paths: &[PathBuf]) -> GitAwareness {
    if !is_git_worktree(project_root) {
        return GitAwareness::NotARepo;
    }

    if managed_paths.is_empty() {
        return GitAwareness::NoManagedSkills;
    }

    let existing_rel: Vec<String> = managed_paths
        .iter()
        .filter(|p| fs::symlink_metadata(p).is_ok())
        .filter_map(|p| {
            p.strip_prefix(project_root)
                .ok()
                .map(|r| r.to_string_lossy().replace('\\', "/"))
        })
        .collect();

    if existing_rel.is_empty() {
        return GitAwareness::NoManagedSkills;
    }

    let mut tracked_count = 0usize;
    let mut untracked_paths = Vec::new();
    let mut mixed_within_dir = false;

    for rel in &existing_rel {
        let tracked = git_has_tracked_files(project_root, rel);
        if tracked {
            tracked_count += 1;
            if git_has_untracked_unignored_files(project_root, rel) {
                mixed_within_dir = true;
            }
        } else {
            untracked_paths.push(rel.clone());
        }
    }

    let ignored_set = if untracked_paths.is_empty() {
        BTreeSet::new()
    } else {
        git_check_ignored(project_root, &untracked_paths)
    };

    let untracked_unignored = untracked_paths
        .iter()
        .filter(|p| !ignored_set.contains(*p))
        .count();
    let ignored_count = untracked_paths.len() - untracked_unignored;

    if tracked_count == 0 && untracked_unignored == 0 && ignored_count > 0 {
        GitAwareness::Ignored
    } else if tracked_count > 0 && untracked_unignored == 0 && ignored_count == 0 && !mixed_within_dir
    {
        GitAwareness::Tracked
    } else if tracked_count == 0 && untracked_unignored == 0 && ignored_count == 0 {
        GitAwareness::NoManagedSkills
    } else {
        GitAwareness::UntrackedOrMixed {
            untracked: untracked_unignored + usize::from(mixed_within_dir),
            tracked: tracked_count,
        }
    }
}

/// Computes sorted, deduplicated `.gitignore` entries per `02_DESIGN.md §6.2`.
///
/// Never emits a blanket `/.agents/skills/` rule or `/.skills-companion.toml`.
pub fn compute_managed_ignore_entries(
    project_root: &Path,
    effective_enabled: &BTreeSet<String>,
    active_dirs: &BTreeSet<String>,
    ledger: &StateLedger,
    metadata_present: (bool, bool),
) -> Vec<String> {
    let mut entries = BTreeSet::new();

    if metadata_present.0 {
        entries.insert("/.agents/.skills-companion-state.json".to_string());
    }
    if metadata_present.1 {
        entries.insert("/.agents/.skills-companion.lock".to_string());
    }
    if fs::symlink_metadata(project_root.join(crate::mcp::journal::STATE_PATH)).is_ok() {
        entries.extend(mcp_private_ignore_entries());
    }

    for skill in effective_enabled {
        entries.insert(format!("/.agents/skills/{skill}/"));
        for dir in active_dirs {
            let clean_dir = dir.trim_matches('/');
            if !clean_dir.is_empty() {
                entries.insert(format!("/{clean_dir}/{skill}"));
            }
        }
    }

    // Preserve ignore coverage for any deferred/remaining ledger deployment.
    for (skill, deployed) in &ledger.deployed {
        if !effective_enabled.contains(skill) {
            let canonical_dir = project_root.join(".agents").join("skills").join(skill);
            if fs::symlink_metadata(&canonical_dir).is_ok() {
                entries.insert(format!("/.agents/skills/{skill}/"));
            }
            for link in &deployed.links {
                let clean_link = link.trim_start_matches('/');
                if !clean_link.is_empty() {
                    entries.insert(format!("/{clean_link}"));
                }
            }
        }
    }

    entries.into_iter().collect()
}

fn mcp_private_ignore_entries() -> impl Iterator<Item = String> {
    let prefix = crate::mcp::journal::STAGING_PREFIX;
    [
        format!("/{}", crate::mcp::journal::STATE_PATH),
        format!("/{prefix}*"),
        format!("/.agents/{prefix}*"),
        format!("/.codex/{prefix}*"),
        "/.agents/.skills-companion-mcp-state.tmp.*".into(),
    ]
    .into_iter()
}

/// Adds MCP private ignore rules while preserving rules belonging to the skill scope.
///
/// # Errors
///
/// Fails if the shared ignore file is unsafe or unreadable.
pub fn mcp_ignore_entries(root: &Path, protected: &[PathBuf]) -> Result<Vec<String>, AppError> {
    let path = root.join(".gitignore");
    validate_gitignore_path(root, &path, protected)?;
    let mut entries = BTreeSet::from(["/.agents/.skills-companion.lock".to_string()]);
    match fs::read_to_string(&path) {
        Ok(content) => {
            let lines: Vec<_> = content.split('\n').collect();
            if let Some((start, end)) = find_marker_span(&lines) {
                entries.extend(lines[start + 1..end].iter().map(|line| (*line).to_owned()));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(AppError::io(format!("reading '{}'", path.display()), error)),
    }
    entries.extend(mcp_private_ignore_entries());
    Ok(entries.into_iter().collect())
}

/// Returns `true` if `<project_root>/.gitignore` exists within the project boundary and contains
/// a managed marker-fenced block.
pub fn has_managed_gitignore_block(project_root: &Path, protected: &[PathBuf]) -> bool {
    let gitignore_path = project_root.join(".gitignore");
    if validate_gitignore_path(project_root, &gitignore_path, protected).is_err() {
        return false;
    }
    let Ok(content) = fs::read_to_string(&gitignore_path) else {
        return false;
    };
    let lines: Vec<&str> = content.split('\n').collect();
    find_marker_span(&lines).is_some()
}

/// Updates (or removes if `entries` is empty) the marker-fenced block in `<project_root>/.gitignore`.
///
/// Never runs `git rm --cached`. Reports any currently tracked paths matching `entries` so the
/// caller can emit an informational warning.
pub fn sync_gitignore(
    project_root: &Path,
    entries: &[String],
    protected: &[PathBuf],
) -> Result<GitignoreOutcome, AppError> {
    let gitignore_path = project_root.join(".gitignore");
    validate_gitignore_path(project_root, &gitignore_path, protected)?;

    if entries.is_empty() {
        let removed_block = remove_gitignore_block(project_root, protected)?;
        return Ok(GitignoreOutcome {
            changed: removed_block,
            removed_block,
            tracked_paths: Vec::new(),
        });
    }

    let existing = match fs::read_to_string(&gitignore_path) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(AppError::io(
                format!("reading '{}'", gitignore_path.display()),
                e,
            ));
        }
    };

    let block = format_fenced_block(entries);
    let updated = match existing.as_deref() {
        Some(content) => upsert_fenced_block(content, &block),
        None => format!("{block}\n"),
    };

    let changed = existing.as_deref() != Some(updated.as_str());
    if changed {
        atomic_write_bytes(&gitignore_path, updated.as_bytes())?;
    }

    let tracked_paths = if is_git_worktree(project_root) {
        find_tracked_among_entries(project_root, entries)
    } else {
        Vec::new()
    };

    Ok(GitignoreOutcome {
        changed,
        removed_block: false,
        tracked_paths,
    })
}

/// Strips the managed fenced block from `<project_root>/.gitignore` while preserving all user lines.
pub fn remove_gitignore_block(
    project_root: &Path,
    protected: &[PathBuf],
) -> Result<bool, AppError> {
    let gitignore_path = project_root.join(".gitignore");
    validate_gitignore_path(project_root, &gitignore_path, protected)?;

    let existing = match fs::read_to_string(&gitignore_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(AppError::io(
                format!("reading '{}'", gitignore_path.display()),
                e,
            ));
        }
    };

    let Some(stripped) = strip_fenced_block(&existing) else {
        return Ok(false);
    };

    if stripped != existing {
        atomic_write_bytes(&gitignore_path, stripped.as_bytes())?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn validate_gitignore_path(
    project_root: &Path,
    gitignore_path: &Path,
    protected: &[PathBuf],
) -> Result<(), AppError> {
    let canonical_root = canonicalize_project_root(project_root)?;
    check_containment(gitignore_path, &canonical_root, protected)?;
    if let Ok(meta) = fs::symlink_metadata(gitignore_path)
        && meta.file_type().is_symlink()
    {
        let resolved = fs::canonicalize(gitignore_path).map_err(|_| {
            HardBlocker::PathEscapesProject {
                path: gitignore_path.to_path_buf(),
                resolved_ancestor: fs::read_link(gitignore_path)
                    .unwrap_or_else(|_| gitignore_path.to_path_buf()),
            }
        })?;
        if !resolved.starts_with(&canonical_root) {
            return Err(HardBlocker::PathEscapesProject {
                path: gitignore_path.to_path_buf(),
                resolved_ancestor: resolved,
            }
            .into());
        }
    }
    Ok(())
}

fn format_fenced_block(entries: &[String]) -> String {
    let mut lines = Vec::with_capacity(entries.len() + 2);
    lines.push(GITIGNORE_START_MARKER);
    for entry in entries {
        lines.push(entry.as_str());
    }
    lines.push(GITIGNORE_END_MARKER);
    lines.join("\n")
}

fn upsert_fenced_block(content: &str, block: &str) -> String {
    let lines: Vec<&str> = content.split('\n').collect();
    if let Some((start_idx, end_idx)) = find_marker_span(&lines) {
        let mut out_lines: Vec<&str> = Vec::new();
        out_lines.extend_from_slice(&lines[..start_idx]);
        out_lines.push(block);
        out_lines.extend_from_slice(&lines[end_idx + 1..]);
        let mut joined = out_lines.join("\n");
        if content.ends_with('\n') && !joined.ends_with('\n') {
            joined.push('\n');
        }
        return joined;
    }

    if content.is_empty() {
        return format!("{block}\n");
    }

    let mut out = content.to_string();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(block);
    out.push('\n');
    out
}

fn strip_fenced_block(content: &str) -> Option<String> {
    let trailing_newline = content.ends_with('\n');
    let mut lines: Vec<&str> = content.split('\n').collect();
    // If content ends with '\n', the final split element is ""; keep track of it explicitly.
    if trailing_newline && lines.last() == Some(&"") {
        lines.pop();
    }

    let (start_idx, end_idx) = find_marker_span(&lines)?;

    let mut remaining: Vec<&str> = Vec::with_capacity(lines.len());
    remaining.extend_from_slice(&lines[..start_idx]);
    // Drop a single blank separator line if it was immediately after or before the removed block
    // and would otherwise leave a trailing blank line.
    let after_start = end_idx + 1;
    if after_start < lines.len() && lines[after_start].is_empty() && start_idx > 0 && lines[start_idx - 1].is_empty() {
        remaining.extend_from_slice(&lines[after_start + 1..]);
    } else {
        remaining.extend_from_slice(&lines[after_start..]);
    }

    if remaining.is_empty() {
        Some(String::new())
    } else {
        let mut out = remaining.join("\n");
        if trailing_newline {
            out.push('\n');
        }
        Some(out)
    }
}

fn find_marker_span(lines: &[&str]) -> Option<(usize, usize)> {
    let start = lines.iter().position(|l| l.trim_end() == GITIGNORE_START_MARKER)?;
    let rel_end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_end() == GITIGNORE_END_MARKER)?;
    Some((start, start + 1 + rel_end))
}

fn is_git_worktree(project_root: &Path) -> bool {
    let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(project_root)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
    else {
        return false;
    };
    output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true"
}

fn git_has_tracked_files(project_root: &Path, rel: &str) -> bool {
    let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(project_root)
        .args(["ls-files", "-z", "--", rel])
        .output()
    else {
        return false;
    };
    output.status.success() && !output.stdout.is_empty()
}

fn git_has_untracked_unignored_files(project_root: &Path, rel: &str) -> bool {
    let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(project_root)
        .args(["ls-files", "-z", "--others", "--exclude-standard", "--", rel])
        .output()
    else {
        return false;
    };
    output.status.success() && !output.stdout.is_empty()
}

fn git_check_ignored(project_root: &Path, rel_paths: &[String]) -> BTreeSet<String> {
    let mut ignored = BTreeSet::new();
    let Ok(mut child) = Command::new("git")
        .arg("-C")
        .arg(project_root)
        .args(["check-ignore", "-z", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return ignored;
    };

    if let Some(mut stdin) = child.stdin.take() {
        for path in rel_paths {
            let _ = stdin.write_all(path.as_bytes());
            let _ = stdin.write_all(b"\0");
        }
    }

    let Ok(output) = child.wait_with_output() else {
        return ignored;
    };
    if !output.status.success() && output.status.code() != Some(1) {
        return ignored;
    }

    for part in output.stdout.split(|&b| b == 0) {
        if !part.is_empty()
            && let Ok(s) = std::str::from_utf8(part)
        {
            ignored.insert(s.to_string());
        }
    }
    ignored
}

fn find_tracked_among_entries(project_root: &Path, entries: &[String]) -> Vec<String> {
    let mut tracked = Vec::new();
    for entry in entries {
        let rel = entry.trim_start_matches('/').trim_end_matches('/');
        if rel.is_empty() {
            continue;
        }
        if git_has_tracked_files(project_root, rel) {
            tracked.push(entry.clone());
        }
    }
    tracked
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::process::Command;

    use tempfile::TempDir;

    use crate::ledger::{DeployedSkill, StateLedger};

    use super::{
        GITIGNORE_END_MARKER, GITIGNORE_START_MARKER, GitAwareness,
        compute_managed_ignore_entries, inspect_git_awareness, remove_gitignore_block,
        sync_gitignore,
    };

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn compute_entries_handles_active_deferred_and_lock_retention() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(proj.join(".agents/skills/deferred-skill")).unwrap();

        let mut eff = BTreeSet::new();
        eff.insert("rust-review".to_string());
        let mut active_dirs = BTreeSet::new();
        active_dirs.insert(".codex/skills".to_string());

        let mut ledger = StateLedger::default();
        ledger.deployed.insert(
            "deferred-skill".to_string(),
            DeployedSkill {
                content_hash: "sha256:11".to_string(),
                deployed_at: "2026-12-02T01:00:00Z".to_string(),
                links: vec![".cursor/skills/deferred-skill".to_string()],
            },
        );

        let entries = compute_managed_ignore_entries(&proj, &eff, &active_dirs, &ledger, (true, true));
        assert_eq!(
            entries,
            vec![
                "/.agents/.skills-companion-state.json",
                "/.agents/.skills-companion.lock",
                "/.agents/skills/deferred-skill/",
                "/.agents/skills/rust-review/",
                "/.codex/skills/rust-review",
                "/.cursor/skills/deferred-skill",
            ]
        );
        assert!(!entries.contains(&"/.agents/skills/".to_string()));
        assert!(!entries.contains(&"/.skills-companion.toml".to_string()));

        // After disabling final skill, lock & state remain ignored if still present on disk.
        let empty = BTreeSet::new();
        let empty_ledger = StateLedger::default();
        let retained = compute_managed_ignore_entries(
            &proj,
            &empty,
            &active_dirs,
            &empty_ledger,
            (true, true),
        );
        assert_eq!(
            retained,
            vec![
                "/.agents/.skills-companion-state.json",
                "/.agents/.skills-companion.lock",
            ]
        );
    }

    #[test]
    fn git_awareness_and_fenced_gitignore_preserve_user_lines_and_warn_without_untracking() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("repo");
        fs::create_dir_all(&proj).unwrap();

        // Not a git repo
        assert_eq!(inspect_git_awareness(&proj, &[]), GitAwareness::NotARepo);

        git(&proj, &["init", "-q"]);
        git(&proj, &["config", "user.email", "test@example.com"]);
        git(&proj, &["config", "user.name", "Tester"]);

        assert_eq!(
            inspect_git_awareness(&proj, &[]),
            GitAwareness::NoManagedSkills
        );

        // Create managed skill dir and symlink
        let skill_dir = proj.join(".agents/skills/alpha");
        let link_dir = proj.join(".codex/skills");
        let link_path = link_dir.join("alpha");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::create_dir_all(&link_dir).unwrap();
        fs::write(skill_dir.join("SKILL.md"), "# Alpha\n").unwrap();
        symlink("../../.agents/skills/alpha", &link_path).unwrap();

        let managed = vec![skill_dir.clone(), link_path.clone()];
        assert_eq!(
            inspect_git_awareness(&proj, &managed),
            GitAwareness::UntrackedOrMixed {
                untracked: 2,
                tracked: 0
            }
        );

        // User already has lines in .gitignore
        fs::write(proj.join(".gitignore"), "target/\n*.log\n").unwrap();

        let entries = vec![
            "/.agents/.skills-companion.lock".to_string(),
            "/.agents/skills/alpha/".to_string(),
            "/.codex/skills/alpha".to_string(),
        ];
        let out = sync_gitignore(&proj, &entries, &[]).unwrap();
        assert!(out.changed);
        assert!(out.tracked_paths.is_empty());

        let content = fs::read_to_string(proj.join(".gitignore")).unwrap();
        assert!(content.starts_with("target/\n*.log\n"));
        assert!(content.contains(GITIGNORE_START_MARKER));
        assert!(content.contains(GITIGNORE_END_MARKER));

        // Now git-awareness sees Ignored
        assert_eq!(inspect_git_awareness(&proj, &managed), GitAwareness::Ignored);

        // Update block in place without duplicating user lines
        let entries2 = vec![
            "/.agents/.skills-companion.lock".to_string(),
            "/.agents/skills/alpha/".to_string(),
        ];
        sync_gitignore(&proj, &entries2, &[]).unwrap();
        let content2 = fs::read_to_string(proj.join(".gitignore")).unwrap();
        assert!(content2.starts_with("target/\n*.log\n"));
        assert_eq!(content2.matches(GITIGNORE_START_MARKER).count(), 1);

        // Remove block cleanly preserves user lines
        assert!(remove_gitignore_block(&proj, &[]).unwrap());
        let content3 = fs::read_to_string(proj.join(".gitignore")).unwrap();
        assert_eq!(content3, "target/\n*.log\n");

        // Force-add & commit managed skill, then sync_gitignore warns without running git rm --cached
        git(&proj, &["add", "-f", ".agents/skills/alpha/SKILL.md"]);
        git(&proj, &["commit", "-q", "-m", "commit skill"]);
        assert_eq!(
            inspect_git_awareness(&proj, std::slice::from_ref(&skill_dir)),
            GitAwareness::Tracked
        );

        let warn_out = sync_gitignore(&proj, &entries, &[]).unwrap();
        assert!(warn_out
            .tracked_paths
            .contains(&"/.agents/skills/alpha/".to_string()));
        // Still tracked in index (never ran git rm --cached)
        assert_eq!(
            inspect_git_awareness(&proj, &[skill_dir]),
            GitAwareness::Tracked
        );
    }
}
