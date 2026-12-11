//! Preflight and commit blocker states for `agent-env`.
//!
//! Blockers represent expected domain gate conditions rather than operational errors:
//! - [`HardBlocker`] (Class A): unconditional blockers never bypassed by `--force`.
//! - [`ConfirmableBlocker`] (Class B): fingerprinted collisions/edits/embedded-git
//!   warnings bypassable via `--force` or TUI/desktop confirmation.

use std::fmt;
use std::path::{Path, PathBuf};

/// Fingerprint key used for exact Phase 3a confirmation subset checks.
pub type BlockerKey = ConfirmableBlocker;

/// Class A unconditional hard blocker (never bypassed by `--force` or confirmation).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HardBlocker {
    stale: bool,
    message: String,
}

impl HardBlocker {
    /// Creates a non-stale Class A hard blocker with a human-readable message.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            stale: false,
            message: message.into(),
        }
    }

    /// Creates a Class A stale-snapshot blocker indicating on-disk state changed since planning.
    #[must_use]
    pub fn stale_snapshot(changed_file: impl fmt::Display) -> Self {
        Self {
            stale: true,
            message: format!(
                "project state changed on disk since planning ('{changed_file}'); re-run to refresh"
            ),
        }
    }

    /// Returns `true` when this blocker indicates that on-disk state changed since planning.
    #[must_use]
    pub const fn is_stale(&self) -> bool {
        self.stale
    }

    /// Returns the human-readable blocker description.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for HardBlocker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Class B confirmable blockers (bypassable via TUI/desktop confirmation or CLI `--force` when no Class A blockers exist).
///
/// Every variant carries a live content/target fingerprint so Phase 3a re-preflight
/// under lock can verify `current_blockers.is_subset(&confirmed_blockers)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ConfirmableBlocker {
    /// Unrecorded canonical skill directory differs from central library content.
    UnmanagedCanonicalCollision {
        skill: String,
        path: PathBuf,
        live_hash: String,
    },

    /// Foreign file, directory, or non-managed symlink occupies an agent symlink target.
    ForeignSymlinkTarget {
        skill: String,
        path: PathBuf,
        entry_fingerprint: String,
    },

    /// Deleting or overwriting a ledger-tracked canonical copy would discard local edits.
    LocalEditLoss {
        skill: String,
        path: PathBuf,
        live_hash: String,
    },

    /// Canonical copy contains an embedded `.git` directory or worktree gitfile.
    EmbeddedGitRepo {
        skill: String,
        path: PathBuf,
        git_path: PathBuf,
    },

    /// An MCP action would discard a manual edit or additional settings.
    McpEdit {
        server: String,
        agent: &'static str,
        action: crate::mcp::plan::ActionKind,
        transition: crate::mcp::journal::Transition,
        fields: String,
    },
}

impl ConfirmableBlocker {
    /// Returns the skill or MCP server name associated with this blocker.
    #[must_use]
    pub fn skill(&self) -> &str {
        match self {
            Self::UnmanagedCanonicalCollision { skill, .. }
            | Self::ForeignSymlinkTarget { skill, .. }
            | Self::LocalEditLoss { skill, .. }
            | Self::EmbeddedGitRepo { skill, .. } => skill,
            Self::McpEdit { server, .. } => server,
        }
    }

    /// Returns the affected filesystem path associated with a skill blocker, if any.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::UnmanagedCanonicalCollision { path, .. }
            | Self::ForeignSymlinkTarget { path, .. }
            | Self::LocalEditLoss { path, .. }
            | Self::EmbeddedGitRepo { path, .. } => Some(path),
            Self::McpEdit { .. } => None,
        }
    }
}

impl fmt::Display for ConfirmableBlocker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnmanagedCanonicalCollision {
                skill,
                path,
                live_hash,
            } => write!(
                f,
                "unmanaged canonical collision for skill '{skill}' at '{}' ({live_hash})",
                path.display()
            ),
            Self::ForeignSymlinkTarget {
                skill,
                path,
                entry_fingerprint,
            } => write!(
                f,
                "foreign entry blocks symlink for skill '{skill}' at '{}' ({entry_fingerprint})",
                path.display()
            ),
            Self::LocalEditLoss {
                skill,
                path,
                live_hash,
            } => write!(
                f,
                "local edits would be lost for skill '{skill}' at '{}' ({live_hash})",
                path.display()
            ),
            Self::EmbeddedGitRepo {
                skill,
                path,
                git_path,
            } => write!(
                f,
                "embedded git repository detected inside skill '{skill}' at '{}' (found '{}')",
                path.display(),
                git_path.display()
            ),
            Self::McpEdit {
                server,
                agent,
                action,
                fields,
                ..
            } => {
                let name = crate::agent::find(agent)
                    .map_or(*agent, crate::agent::AgentAdapter::display_name);
                write!(f, "confirm MCP {action} for '{server}' in {name}{fields}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use super::{ConfirmableBlocker, HardBlocker};

    #[test]
    fn hard_blocker_messages_never_suggest_force() {
        let blockers = vec![
            HardBlocker::new("missing skill in Skills Manager library: 'ghost'"),
            HardBlocker::stale_snapshot(".agent-env.toml"),
        ];

        assert!(!blockers[0].is_stale());
        assert!(blockers[1].is_stale());

        for blocker in blockers {
            let msg = blocker.to_string();
            assert!(
                !msg.contains("--force"),
                "Class A blocker message unexpectedly mentioned --force: {msg}"
            );
        }
    }

    #[test]
    fn confirmable_blocker_fingerprints_drive_subset_checks() {
        let confirmed_item = ConfirmableBlocker::LocalEditLoss {
            skill: "rust-review".to_string(),
            path: PathBuf::from(".agents/skills/rust-review"),
            live_hash: "sha256:aaaa".to_string(),
        };
        let mut confirmed = HashSet::new();
        confirmed.insert(confirmed_item.clone());

        let same_current: HashSet<_> = [confirmed_item].into_iter().collect();
        assert!(same_current.is_subset(&confirmed));

        let edited_current: HashSet<_> = [ConfirmableBlocker::LocalEditLoss {
            skill: "rust-review".to_string(),
            path: PathBuf::from(".agents/skills/rust-review"),
            live_hash: "sha256:bbbb".to_string(),
        }]
        .into_iter()
        .collect();
        assert!(!edited_current.is_subset(&confirmed));

        let foreign = ConfirmableBlocker::ForeignSymlinkTarget {
            skill: "rust-review".to_string(),
            path: PathBuf::from(".codex/skills/rust-review"),
            entry_fingerprint: "symlink:../other".to_string(),
        };
        assert_eq!(foreign.skill(), "rust-review");
        assert_eq!(
            foreign.path(),
            Some(PathBuf::from(".codex/skills/rust-review").as_path())
        );
    }
}
