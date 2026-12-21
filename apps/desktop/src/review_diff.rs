//! Safe, bounded local-edit comparison for the desktop `Review…` workflow.
//!
//! Restricts file traversal to the intended skill roots, skips symlinks without following them,
//! omits sensitive files and secret-looking lines, summarizes binary or large files, and shows
//! field names only for MCP changes.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use agent_env::project::Project;
use nsh_core::prelude::*;

use crate::ui;

const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_DIFF_LINES: usize = 80;
const MAX_FILES: usize = 32;

/// Single line inside a bounded text diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DiffLine {
    Removed(String),
    Added(String),
}

/// Classification of one changed file in a skill directory comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileDiffKind {
    Text {
        lines: Vec<DiffLine>,
        truncated: usize,
    },
    Binary {
        library_bytes: Option<u64>,
        local_bytes: Option<u64>,
    },
    Large {
        library_bytes: Option<u64>,
        local_bytes: Option<u64>,
    },
    Sensitive,
    SkippedSymlink,
}

/// One changed entry inside a skill directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileDiff {
    pub(crate) relative_path: String,
    pub(crate) kind: FileDiffKind,
}

/// Bounded comparison between a central library skill directory and a local project copy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SkillDiff {
    pub(crate) files: Vec<FileDiff>,
    pub(crate) omitted_files: usize,
}

/// Field-names-only summary of planned MCP edits for one target agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct McpAgentDiffSummary {
    pub(crate) agent: &'static str,
    pub(crate) display_name: &'static str,
    pub(crate) summary: String,
}

/// Compares `library_root` (expected) against `local_root` (edited) safely within both roots.
pub(crate) fn compare_skill_dirs(library_root: &Path, local_root: &Path) -> SkillDiff {
    let mut paths = BTreeSet::new();
    let mut symlinks = BTreeSet::new();
    collect_relative_paths(library_root, Path::new(""), &mut paths, &mut symlinks);
    collect_relative_paths(local_root, Path::new(""), &mut paths, &mut symlinks);

    let mut files = Vec::new();
    let mut omitted_files = 0usize;

    for rel in symlinks {
        if files.len() >= MAX_FILES {
            omitted_files += 1;
            continue;
        }
        files.push(FileDiff {
            relative_path: rel.to_string_lossy().into_owned(),
            kind: FileDiffKind::SkippedSymlink,
        });
    }

    for rel in paths {
        if !is_safe_relative(&rel) {
            continue;
        }
        let lib_path = library_root.join(&rel);
        let loc_path = local_root.join(&rel);
        let Some(kind) = diff_one_file(&rel, &lib_path, &loc_path) else {
            continue;
        };
        if files.len() >= MAX_FILES {
            omitted_files += 1;
            continue;
        }
        files.push(FileDiff {
            relative_path: rel.to_string_lossy().into_owned(),
            kind,
        });
    }

    SkillDiff {
        files,
        omitted_files,
    }
}

/// Derives field-names-only summaries for an MCP server's planned native changes.
pub(crate) fn mcp_change_field_summary(
    project: &Project,
    server_id: &str,
) -> Vec<McpAgentDiffSummary> {
    let entry_key = project
        .definitions()
        .map_or(server_id, |reg| reg.server_key(server_id));
    let Some(plan) = project.mcp_plan() else {
        return Vec::new();
    };
    let mut summaries = Vec::new();
    for file in &plan.files {
        let display_name = agent_env::agent::display_name(file.agent);
        for action in file.actions.iter().filter(|a| a.server == entry_key) {
            let fields = if action.discarded_fields.is_empty() {
                "connection fields".to_owned()
            } else {
                action.discarded_fields.join(", ")
            };
            summaries.push(McpAgentDiffSummary {
                agent: file.agent,
                display_name,
                summary: format!("{display_name}: {} ({fields})", action.kind),
            });
        }
        if let Some(status) = file.statuses.get(entry_key)
            && !file.actions.iter().any(|a| a.server == entry_key)
            && *status != agent_env::project::mcp::plan::DeploymentStatus::InSync
        {
            summaries.push(McpAgentDiffSummary {
                agent: file.agent,
                display_name,
                summary: format!("{display_name}: {}", status.label()),
            });
        }
    }
    summaries
}

/// Renders a bounded inline skill diff panel for the `Review…` bar.
pub(crate) fn render_skill_diff(diff: &SkillDiff) -> AnyElement {
    if diff.files.is_empty() {
        return text("No readable file differences found.")
            .text_size(px(12.0))
            .text_color(ui::muted_foreground)
            .into_element();
    }

    let mut list = view().gap_2().p_2();
    for file in &diff.files {
        let mut entry = view()
            .gap_1()
            .p_2()
            .rounded_sm()
            .border_1()
            .border_color(ui::border)
            .bg(ui::card_surface)
            .child(
                text(file.relative_path.clone())
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD),
            );
        match &file.kind {
            FileDiffKind::Text { lines, truncated } => {
                for line in lines {
                    let (prefix, content, color): (&str, &str, ui::ThemeColor) = match line {
                        DiffLine::Removed(s) => ("- ", s.as_str(), ui::danger_foreground),
                        DiffLine::Added(s) => ("+ ", s.as_str(), ui::success_foreground),
                    };
                    entry = entry.child(
                        text(format!("{prefix}{content}"))
                            .text_size(px(11.5))
                            .text_color(color),
                    );
                }
                if *truncated > 0 {
                    entry = entry.child(
                        text(format!("… ({truncated} more lines omitted)"))
                            .text_size(px(11.0))
                            .text_color(ui::muted_foreground),
                    );
                }
            }
            FileDiffKind::Binary {
                library_bytes,
                local_bytes,
            } => {
                entry = entry.child(
                    text(format!(
                        "Binary file changed (library: {}, local: {})",
                        format_opt_bytes(*library_bytes),
                        format_opt_bytes(*local_bytes)
                    ))
                    .text_size(px(11.5))
                    .text_color(ui::muted_foreground),
                );
            }
            FileDiffKind::Large {
                library_bytes,
                local_bytes,
            } => {
                entry = entry.child(
                    text(format!(
                        "Large file changed (library: {}, local: {}; preview omitted)",
                        format_opt_bytes(*library_bytes),
                        format_opt_bytes(*local_bytes)
                    ))
                    .text_size(px(11.5))
                    .text_color(ui::muted_foreground),
                );
            }
            FileDiffKind::Sensitive => {
                entry = entry.child(
                    text("Sensitive file changed (contents omitted).")
                        .text_size(px(11.5))
                        .text_color(ui::warning_foreground),
                );
            }
            FileDiffKind::SkippedSymlink => {
                entry = entry.child(
                    text("Symlink skipped for safety.")
                        .text_size(px(11.5))
                        .text_color(ui::muted_foreground),
                );
            }
        }
        list = list.child(entry);
    }
    if diff.omitted_files > 0 {
        list = list.child(
            text(format!("… and {} more files", diff.omitted_files))
                .text_size(px(11.5))
                .text_color(ui::muted_foreground),
        );
    }

    view()
        .test_id("review-skill-diff")
        .rounded_md()
        .border_1()
        .border_color(ui::border)
        .bg(ui::workspace_surface)
        .overflow_hidden()
        .child(scroll().max_h(px(220.0)).child(list))
        .into_element()
}

/// Renders field-names-only MCP change summaries for the `Review…` bar.
pub(crate) fn render_mcp_diff(summaries: &[McpAgentDiffSummary]) -> AnyElement {
    let mut list = view().gap_1().p_2();
    if summaries.is_empty() {
        list = list.child(
            text("No native MCP field changes detected.")
                .text_size(px(12.0))
                .text_color(ui::muted_foreground),
        );
    } else {
        for item in summaries {
            list = list.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(ui::agent_badge(item.agent, item.display_name))
                    .child(
                        text(item.summary.clone())
                            .text_size(px(12.0))
                            .text_color(ui::muted_foreground),
                    ),
            );
        }
    }
    view()
        .test_id("review-mcp-diff")
        .rounded_md()
        .border_1()
        .border_color(ui::border)
        .bg(ui::workspace_surface)
        .child(list)
        .into_element()
}

fn collect_relative_paths(
    root: &Path,
    prefix: &Path,
    files: &mut BTreeSet<PathBuf>,
    symlinks: &mut BTreeSet<PathBuf>,
) {
    let dir = if prefix.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(prefix)
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let rel = if prefix.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            prefix.join(&name)
        };
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            symlinks.insert(rel);
        } else if ft.is_dir() {
            collect_relative_paths(root, &rel, files, symlinks);
        } else if ft.is_file() {
            files.insert(rel);
        }
    }
}

fn is_safe_relative(path: &Path) -> bool {
    !path.is_absolute() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

fn is_sensitive_path(rel: &Path) -> bool {
    let Some(name) = rel.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    lower == ".env"
        || lower.starts_with(".env.")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.contains("secret")
        || lower.contains("credential")
}

fn sanitize_line(line: &str) -> String {
    let upper = line.to_ascii_uppercase();
    let looks_secret = upper.contains("API_KEY")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper.contains("TOKEN=")
        || line.contains("Bearer ")
        || line.contains("ghp_")
        || line.contains("sk_live_")
        || line.contains("sk-");
    if looks_secret {
        "[sensitive line omitted]".to_owned()
    } else {
        line.to_owned()
    }
}

fn diff_one_file(rel: &Path, lib_path: &Path, loc_path: &Path) -> Option<FileDiffKind> {
    let lib_meta = fs::symlink_metadata(lib_path).ok();
    let loc_meta = fs::symlink_metadata(loc_path).ok();
    if lib_meta
        .as_ref()
        .is_some_and(|m| m.file_type().is_symlink())
        || loc_meta
            .as_ref()
            .is_some_and(|m| m.file_type().is_symlink())
    {
        return Some(FileDiffKind::SkippedSymlink);
    }

    let lib_len = lib_meta.as_ref().filter(|m| m.is_file()).map(|m| m.len());
    let loc_len = loc_meta.as_ref().filter(|m| m.is_file()).map(|m| m.len());

    if is_sensitive_path(rel) {
        let lib_bytes = lib_len.and_then(|_| fs::read(lib_path).ok());
        let loc_bytes = loc_len.and_then(|_| fs::read(loc_path).ok());
        return (lib_bytes != loc_bytes).then_some(FileDiffKind::Sensitive);
    }

    if lib_len.is_some_and(|n| n > MAX_FILE_BYTES) || loc_len.is_some_and(|n| n > MAX_FILE_BYTES) {
        if lib_len == loc_len
            && let (Ok(a), Ok(b)) = (fs::read(lib_path), fs::read(loc_path))
            && a == b
        {
            return None;
        }
        return Some(FileDiffKind::Large {
            library_bytes: lib_len,
            local_bytes: loc_len,
        });
    }

    let lib_bytes = lib_len.and_then(|_| fs::read(lib_path).ok());
    let loc_bytes = loc_len.and_then(|_| fs::read(loc_path).ok());
    if lib_bytes == loc_bytes {
        return None;
    }

    let lib_text = match &lib_bytes {
        Some(b) if b.contains(&0) => None,
        Some(b) => std::str::from_utf8(b).ok(),
        None => Some(""),
    };
    let loc_text = match &loc_bytes {
        Some(b) if b.contains(&0) => None,
        Some(b) => std::str::from_utf8(b).ok(),
        None => Some(""),
    };

    let (Some(old), Some(new)) = (lib_text, loc_text) else {
        return Some(FileDiffKind::Binary {
            library_bytes: lib_len,
            local_bytes: loc_len,
        });
    };

    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut diff_lines = Vec::new();
    let mut truncated = 0usize;

    let max_len = old_lines.len().max(new_lines.len());
    for i in 0..max_len {
        let o = old_lines.get(i).copied();
        let n = new_lines.get(i).copied();
        if o == n {
            continue;
        }
        if let Some(removed) = o {
            if diff_lines.len() < MAX_DIFF_LINES {
                diff_lines.push(DiffLine::Removed(sanitize_line(removed)));
            } else {
                truncated += 1;
            }
        }
        if let Some(added) = n {
            if diff_lines.len() < MAX_DIFF_LINES {
                diff_lines.push(DiffLine::Added(sanitize_line(added)));
            } else {
                truncated += 1;
            }
        }
    }

    if diff_lines.is_empty() && truncated == 0 {
        return None;
    }

    Some(FileDiffKind::Text {
        lines: diff_lines,
        truncated,
    })
}

fn format_opt_bytes(bytes: Option<u64>) -> String {
    match bytes {
        Some(n) if n >= 1024 => format!("{} KB", n / 1024),
        Some(n) => format!("{n} B"),
        None => "absent".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_text_binary_large_symlinks_and_omits_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let local = tmp.path().join("local");
        let outside = tmp.path().join("outside.txt");
        fs::create_dir_all(&lib).unwrap();
        fs::create_dir_all(&local).unwrap();
        fs::write(&outside, "TOP_SECRET_OUTSIDE_DATA").unwrap();

        // 1. Readable text file with normal + secret-looking lines.
        fs::write(lib.join("SKILL.md"), "line 1\nold line\n").unwrap();
        fs::write(
            local.join("SKILL.md"),
            "line 1\nnew line\nAPI_KEY=super_secret_123\n",
        )
        .unwrap();

        // 2. Binary file.
        fs::write(lib.join("icon.bin"), [0u8, 1, 2]).unwrap();
        fs::write(local.join("icon.bin"), [0u8, 1, 2, 3, 4]).unwrap();

        // 3. Large file (> 64 KiB).
        let big = vec![b'a'; (MAX_FILE_BYTES as usize) + 128];
        fs::write(local.join("huge.txt"), &big).unwrap();

        // 4. Sensitive filename.
        fs::write(local.join(".env"), "TOKEN=never_expose").unwrap();

        // 5. Symlink pointing outside root (must be skipped, never followed).
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, local.join("escape.txt")).unwrap();

        let diff = compare_skill_dirs(&lib, &local);
        let by_path: std::collections::BTreeMap<&str, &FileDiffKind> = diff
            .files
            .iter()
            .map(|f| (f.relative_path.as_str(), &f.kind))
            .collect();

        // Text diff omits secret line.
        match by_path.get("SKILL.md") {
            Some(FileDiffKind::Text { lines, .. }) => {
                assert!(lines.contains(&DiffLine::Removed("old line".into())));
                assert!(lines.contains(&DiffLine::Added("new line".into())));
                assert!(lines.contains(&DiffLine::Added("[sensitive line omitted]".into())));
                for line in lines {
                    let s = match line {
                        DiffLine::Removed(s) | DiffLine::Added(s) => s,
                    };
                    assert!(!s.contains("super_secret_123"));
                }
            }
            other => panic!("expected Text diff for SKILL.md, got {other:?}"),
        }

        // Binary summary.
        assert!(matches!(
            by_path.get("icon.bin"),
            Some(FileDiffKind::Binary {
                library_bytes: Some(3),
                local_bytes: Some(5)
            })
        ));

        // Large summary.
        assert!(matches!(
            by_path.get("huge.txt"),
            Some(FileDiffKind::Large {
                library_bytes: None,
                local_bytes: Some(_)
            })
        ));

        // Sensitive file omitted.
        assert_eq!(by_path.get(".env"), Some(&&FileDiffKind::Sensitive));

        // Symlink skipped.
        #[cfg(unix)]
        assert_eq!(
            by_path.get("escape.txt"),
            Some(&&FileDiffKind::SkippedSymlink)
        );
    }
}
