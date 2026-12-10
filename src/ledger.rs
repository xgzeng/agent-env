//! Deployment state ledger codec (`.agent-env.lock`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::fs_ops::{PendingCleanup, ProjectLock};
use crate::project_state::{self, Section};

pub const CURRENT_LEDGER_VERSION: u32 = 1;

/// Per-skill deployment metadata recorded in `.agent-env.lock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployedSkill {
    pub content_hash: String,
    pub deployed_at: String,
    #[serde(default)]
    pub links: Vec<String>,
}

/// Local deployment state ledger at `<project-root>/.agent-env.lock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateLedger {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub deployed: BTreeMap<String, DeployedSkill>,
    #[serde(default)]
    pub pending_cleanup: Vec<PendingCleanup>,
}

impl Default for StateLedger {
    fn default() -> Self {
        Self {
            version: CURRENT_LEDGER_VERSION,
            deployed: BTreeMap::new(),
            pending_cleanup: Vec::new(),
        }
    }
}

fn default_version() -> u32 {
    CURRENT_LEDGER_VERSION
}

impl StateLedger {
    /// Returns the path to `.agent-env.lock` under `project_root`.
    pub fn path_in(project_root: &Path) -> PathBuf {
        project_root.join(ProjectLock::REL_PATH)
    }

    /// Loads the skill section of project state, defaulting to an empty ledger.
    pub fn load(project_root: &Path) -> Result<Self> {
        Self::read_snapshot(project_root, &[]).map(|(ledger, _)| ledger)
    }

    pub(crate) fn read_snapshot(
        root: &Path,
        protected: &[PathBuf],
    ) -> Result<(Self, Option<[u8; 32]>)> {
        let Some(section) = project_state::read_section(root, protected, Section::Skills)? else {
            return Ok((Self::default(), None));
        };
        let path = Self::path_in(root);
        let snapshot = Sha256::digest(section.to_string().as_bytes()).into();
        let ledger: Self = section.try_into().map_err(|_| {
            anyhow!(
                "invalid project state '{}': invalid skill state structure",
                path.display()
            )
        })?;
        if ledger.version == 0 || ledger.version > CURRENT_LEDGER_VERSION {
            bail!(
                "unsupported schema version {} in '{}' (max supported: {}); please upgrade agent-env",
                ledger.version,
                path.display(),
                CURRENT_LEDGER_VERSION
            );
        }

        Ok((ledger, Some(snapshot)))
    }

    /// Sorts and deduplicates per-skill `links` for deterministic JSON diffs.
    pub fn normalize(&mut self) {
        for skill in self.deployed.values_mut() {
            skill.links.sort();
            skill.links.dedup();
        }
    }

    /// Writes skill deployment state under the already acquired project lock.
    pub fn save(&self, lock: &ProjectLock, protected: &[PathBuf]) -> Result<()> {
        let mut normalized = self.clone();
        normalized.normalize();
        project_state::write_section(lock, protected, Section::Skills, &normalized)
    }
}

/// Returns the current UTC timestamp formatted as RFC 3339 (e.g. `2026-12-02T01:00:00Z`).
pub fn now_utc_rfc3339() -> String {
    Timestamp::now().to_string()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use crate::fs_ops::{CleanupOp, LockOutcome, PendingCleanup, ProjectLock};
    use crate::project_state::{self, Section};

    use super::{DeployedSkill, StateLedger, now_utc_rfc3339};

    fn acquire_lock(root: &std::path::Path) -> ProjectLock {
        match ProjectLock::try_acquire(root, &[]).unwrap() {
            LockOutcome::Acquired(lock) => lock,
            LockOutcome::Blocked(blocker) => panic!("unexpected lock blocker: {blocker}"),
        }
    }

    fn write_section(root: &std::path::Path, source: &str) {
        let value: toml::Table = source.parse().unwrap();
        let lock = acquire_lock(root);
        project_state::write_section(&lock, &[], Section::Skills, &value).unwrap();
    }

    #[test]
    fn ledger_empty_corrupt_version_and_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(&proj).unwrap();

        // Missing -> default
        assert_eq!(StateLedger::load(&proj).unwrap(), StateLedger::default());
        assert_eq!(StateLedger::read_snapshot(&proj, &[]).unwrap().1, None);

        // Invalid skill state fails cleanly
        fs::create_dir_all(proj.join(".agents")).unwrap();
        write_section(&proj, r#"version = "not a ledger""#);
        let msg = format!("{:#}", StateLedger::load(&proj).unwrap_err());
        assert!(msg.contains("invalid project state"), "{msg}");

        // Unsupported version fails fast
        write_section(&proj, "version = 42");
        let msg = format!("{:#}", StateLedger::load(&proj).unwrap_err());
        assert!(msg.contains("unsupported schema version 42"), "{msg}");

        // Older file omitting pending_cleanup defaults to []
        write_section(
            &proj,
            r#"version = 1
[deployed.a]
content_hash = "sha256:00"
deployed_at = "2026-12-02T01:00:00Z"
links = []"#,
        );
        let legacy = StateLedger::load(&proj).unwrap();
        assert!(legacy.pending_cleanup.is_empty());
        assert!(legacy.deployed.contains_key("a"));

        // Full roundtrip with normalized links and pending_cleanup
        let ts = now_utc_rfc3339();
        assert!(ts.ends_with('Z'));
        let mut ledger = StateLedger::default();
        ledger.deployed.insert(
            "rust-review".to_string(),
            DeployedSkill {
                content_hash: "sha256:abcd".to_string(),
                deployed_at: ts,
                links: vec![
                    ".cursor/skills/rust-review".to_string(),
                    ".codex/skills/rust-review".to_string(),
                    ".codex/skills/rust-review".to_string(),
                ],
            },
        );
        ledger
            .pending_cleanup
            .push(PendingCleanup::new(CleanupOp::Tmp, "rust-review"));

        ledger.save(&acquire_lock(&proj), &[]).unwrap();
        assert!(StateLedger::read_snapshot(&proj, &[]).unwrap().1.is_some());

        let reloaded = StateLedger::load(&proj).unwrap();
        assert_eq!(
            reloaded.deployed["rust-review"].links,
            vec![".codex/skills/rust-review", ".cursor/skills/rust-review",]
        );
        assert_eq!(reloaded.pending_cleanup.len(), 1);
    }

    #[test]
    fn ledger_pending_cleanup_rejects_invalid_op_and_traversal() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(proj.join(".agents")).unwrap();

        // Unknown op fails deserialization
        write_section(
            &proj,
            r#"version = 1
[[pending_cleanup]]
op = "evil"
skill = "x"
nonce = "0123456789abcdef""#,
        );
        let msg = format!("{:#}", StateLedger::load(&proj).unwrap_err());
        assert!(msg.contains("invalid project state"), "{msg}");

        // Traversal skill name deserializes cleanly and is caught by PendingCleanup::resolve_path
        write_section(
            &proj,
            r#"version = 1
[[pending_cleanup]]
op = "del"
skill = "../docs"
nonce = "0123456789abcdef""#,
        );
        let loaded = StateLedger::load(&proj).unwrap();
        let err = loaded.pending_cleanup[0]
            .resolve_path(&proj, &[])
            .unwrap_err();
        assert!(err.to_string().contains("invalid pending_cleanup record"));
    }
}
