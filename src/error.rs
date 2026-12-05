//! Core error and blocker taxonomy for `agent-env`.
//!
//! Separates operational failures ([`AppError`]) from preflight/commit gates:
//! - [`HardBlocker`] (Class A): unconditional failures never bypassed by `--force`.
//! - [`ConfirmableBlocker`] (Class B): fingerprinted collisions/edits/embedded-git
//!   warnings bypassable via `--force` or TUI confirmation.

use std::path::{Path, PathBuf};

use thiserror::Error;

/// Fingerprint key used for exact Phase 3a confirmation subset checks.
pub type BlockerKey = ConfirmableBlocker;

/// Class A unconditional hard blockers (never bypassed by `--force` or confirmation).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Error)]
pub enum HardBlocker {
    /// Requested skill does not exist in the local Skills Manager library.
    #[error("missing skill in Skills Manager library: '{name}'")]
    MissingSkill { name: String },

    /// Requested preset does not exist in the local Skills Manager catalog.
    #[error("missing preset in Skills Manager catalog: '{name}'")]
    MissingPreset { name: String },

    /// A selection name matched neither catalog.
    #[error("unknown {kind}: '{name}'")]
    UnknownSelection { kind: &'static str, name: String },

    /// A skill name, relative agent directory, or link segment failed path-segment validation.
    #[error("invalid path segment '{value}': {reason}")]
    InvalidPathSegment { value: String, reason: String },

    /// A resolved path escaped the canonicalized project root.
    #[error(
        "path '{}' escapes project root (resolved ancestor '{}')",
        path.display(),
        resolved_ancestor.display()
    )]
    PathEscapesProject {
        path: PathBuf,
        resolved_ancestor: PathBuf,
    },

    /// A resolved path overlaps a protected Skills Manager or global agent directory.
    #[error(
        "path '{}' overlaps protected directory '{}'",
        path.display(),
        protected.display()
    )]
    PathOverlapsProtected { path: PathBuf, protected: PathBuf },

    /// Another `agent-env` process currently holds the project advisory lock.
    #[error(
        "project lock '{}' is held by another agent-env process",
        lock_path.display()
    )]
    LockHeld { lock_path: PathBuf },

    /// Manifest or state ledger changed on disk between Phase 1 planning and Phase 3 commit.
    #[error("project state changed on disk since planning ('{changed_file}'); re-run to refresh")]
    StaleSnapshot { changed_file: String },

    /// A persisted `pending_cleanup` record failed strict validation before recovery deletion.
    #[error("invalid pending_cleanup record: {reason}")]
    InvalidCleanupRecord { reason: String },

    #[error("{reason}")]
    UnavailableSelection { reason: String },

    /// An MCP preflight condition prevents apply.
    #[error("{reason}")]
    Mcp { reason: String },
}

/// Class B confirmable blockers (bypassable via TUI confirmation or CLI `--force` when no Class A blockers exist).
///
/// Every variant carries a live content/target fingerprint so Phase 3a re-preflight
/// under lock can verify `current_blockers.is_subset(&confirmed_blockers)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Error)]
pub enum ConfirmableBlocker {
    /// Unrecorded canonical skill directory differs from central library content.
    #[error(
        "unmanaged canonical collision for skill '{skill}' at '{}' ({live_hash})",
        path.display()
    )]
    UnmanagedCanonicalCollision {
        skill: String,
        path: PathBuf,
        live_hash: String,
    },

    /// Foreign file, directory, or non-managed symlink occupies an agent symlink target.
    #[error(
        "foreign entry blocks symlink for skill '{skill}' at '{}' ({entry_fingerprint})",
        path.display()
    )]
    ForeignSymlinkTarget {
        skill: String,
        path: PathBuf,
        entry_fingerprint: String,
    },

    /// Deleting or overwriting a ledger-tracked canonical copy would discard local edits.
    #[error(
        "local edits would be lost for skill '{skill}' at '{}' ({live_hash})",
        path.display()
    )]
    LocalEditLoss {
        skill: String,
        path: PathBuf,
        live_hash: String,
    },

    /// Canonical copy contains an embedded `.git` directory or worktree gitfile.
    #[error(
        "embedded git repository detected inside skill '{skill}' at '{}' (found '{}')",
        path.display(),
        git_path.display()
    )]
    EmbeddedGitRepo {
        skill: String,
        path: PathBuf,
        git_path: PathBuf,
    },

    /// An MCP action would discard a manual edit or additional settings.
    #[error("confirm MCP {action} for '{server}' in {}{fields}", path.display())]
    McpEdit {
        server: String,
        path: PathBuf,
        action: crate::mcp::plan::ActionKind,
        transition: crate::mcp::journal::Transition,
        fields: String,
    },
}

impl ConfirmableBlocker {
    /// Returns the skill name associated with this blocker.
    pub fn skill(&self) -> &str {
        match self {
            Self::UnmanagedCanonicalCollision { skill, .. }
            | Self::ForeignSymlinkTarget { skill, .. }
            | Self::LocalEditLoss { skill, .. }
            | Self::EmbeddedGitRepo { skill, .. } => skill,
            Self::McpEdit { server, .. } => server,
        }
    }

    /// Returns the affected filesystem path associated with this blocker.
    pub fn path(&self) -> &Path {
        match self {
            Self::UnmanagedCanonicalCollision { path, .. }
            | Self::ForeignSymlinkTarget { path, .. }
            | Self::LocalEditLoss { path, .. }
            | Self::EmbeddedGitRepo { path, .. }
            | Self::McpEdit { path, .. } => path,
        }
    }
}

/// Top-level library error type for operational and preflight failures.
#[derive(Debug, Error)]
pub enum AppError {
    /// Pure read-only preflight check failed before invoking `skills-manager-cli`.
    #[error(
        "Skills Manager pre-flight failed at '{}': {reason}. Install or initialize Skills Manager first: https://skillsmanager.dev",
        missing_path.display()
    )]
    SkillsManagerPreflight {
        missing_path: PathBuf,
        reason: String,
    },

    /// Invoking `skills-manager-cli` failed or returned invalid output.
    #[error("failed running '{command}': {detail}")]
    SkillsManagerExec { command: String, detail: String },

    /// Explicit `--project` path is invalid.
    #[error("invalid project root '{}': {reason}", path.display())]
    InvalidProjectRoot { path: PathBuf, reason: String },

    /// Manifest or state ledger schema version is newer than supported.
    #[error(
        "unsupported schema version {found} in '{}' (max supported: {max_supported}); please upgrade agent-env",
        path.display()
    )]
    UnsupportedVersion {
        path: PathBuf,
        found: u32,
        max_supported: u32,
    },

    /// A v1 manifest contains MCP selections that require v2.
    #[error("MCP selections in '{}' require manifest version = 2", path.display())]
    McpSelectionsRequireVersionTwo { path: PathBuf },

    /// Native MCP configuration or its private project metadata is unsafe to access.
    #[error("unsafe MCP path '{}': {reason}", path.display())]
    UnsafeMcpPath { path: PathBuf, reason: &'static str },

    /// Private MCP ownership or recovery metadata cannot be trusted.
    #[error("invalid MCP state '{}': {reason}", path.display())]
    InvalidMcpState { path: PathBuf, reason: &'static str },

    /// The local deployment state could not be decoded or encoded safely.
    #[error("invalid project state '{}': {reason}", path.display())]
    InvalidProjectState { path: PathBuf, reason: &'static str },

    /// Native MCP configuration cannot be interpreted safely.
    #[error("invalid MCP config '{}': {reason}", path.display())]
    InvalidMcpConfig { path: PathBuf, reason: &'static str },

    /// MCP deployment halted before all planned changes could commit.
    #[error("MCP apply stopped: {reason}")]
    McpApply { reason: String },

    /// The per-user MCP registry could not be loaded.
    #[error(transparent)]
    McpRegistry(#[from] crate::mcp::registry::RegistryError),

    /// Parsing `.agent-env.toml` failed.
    #[error("failed to parse manifest '{}': {source}", path.display())]
    ConfigParse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    /// Serializing `.agent-env.toml` failed.
    #[error("failed to serialize manifest: {0}")]
    ConfigSerialize(#[from] toml::ser::Error),

    /// JSON parsing or serialization failed.
    #[error("JSON error ({context}): {source}")]
    Json {
        context: String,
        #[source]
        source: serde_json::Error,
    },

    /// Agent toggle targeted an ineligible agent (uninstalled, disabled globally, or canonical).
    #[error("agent '{agent}' is not eligible for project symlink control: {reason}")]
    AgentNotEligible { agent: String, reason: String },

    /// Executing a `git` inspection command failed.
    #[error("git command '{command}' failed: {detail}")]
    Git { command: String, detail: String },

    /// Unconditional Class A hard blocker encountered outside batch plan outcome.
    #[error("{0}")]
    HardBlocked(#[from] HardBlocker),

    /// Underlying filesystem or process I/O error with context.
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },

    /// Deterministic fault injected by test harness hooks.
    #[error("injected fault: {0}")]
    FaultInjected(String),
}

impl AppError {
    /// Wraps a [`std::io::Error`] with a human-readable context string.
    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    /// Wraps a [`serde_json::Error`] with a human-readable context string.
    pub fn json(context: impl Into<String>, source: serde_json::Error) -> Self {
        Self::Json {
            context: context.into(),
            source,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use super::{AppError, ConfirmableBlocker, HardBlocker};

    #[test]
    fn hard_blocker_messages_never_suggest_force() {
        let blockers = vec![
            HardBlocker::MissingSkill {
                name: "ghost".to_string(),
            },
            HardBlocker::MissingPreset {
                name: "missing-preset".to_string(),
            },
            HardBlocker::InvalidPathSegment {
                value: "../escape".to_string(),
                reason: "contains parent directory".to_string(),
            },
            HardBlocker::PathEscapesProject {
                path: PathBuf::from(".codex/skills/a"),
                resolved_ancestor: PathBuf::from("/tmp/outside"),
            },
            HardBlocker::PathOverlapsProtected {
                path: PathBuf::from(".agents/skills/a"),
                protected: PathBuf::from("/home/user/.skills-manager"),
            },
            HardBlocker::LockHeld {
                lock_path: PathBuf::from(".agent-env.lock"),
            },
            HardBlocker::StaleSnapshot {
                changed_file: ".agent-env.toml".to_string(),
            },
            HardBlocker::InvalidCleanupRecord {
                reason: "bad nonce".to_string(),
            },
        ];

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
            PathBuf::from(".codex/skills/rust-review").as_path()
        );
    }

    #[test]
    fn app_error_preflight_mentions_skillsmanager_url() {
        let err = AppError::SkillsManagerPreflight {
            missing_path: PathBuf::from("/tmp/home/.skills-manager"),
            reason: "directory does not exist".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("/tmp/home/.skills-manager"));
        assert!(msg.contains("https://skillsmanager.dev"));
    }
}
