//! Deployment state ledger codec (`.agents/.skills-companion-state.json`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::config;
use crate::error::AppError;
use crate::fs_ops::{
    PendingCleanup, atomic_write_bytes, canonicalize_project_root, check_containment,
    ensure_dir_contained,
};

pub const LEDGER_REL_PATH: &str = ".agents/.skills-companion-state.json";
pub const CURRENT_LEDGER_VERSION: u32 = 1;

/// Per-skill deployment metadata recorded in `.agents/.skills-companion-state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployedSkill {
    pub content_hash: String,
    pub deployed_at: String,
    #[serde(default)]
    pub links: Vec<String>,
}

/// Local deployment state ledger at `<project-root>/.agents/.skills-companion-state.json`.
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
    /// Returns the path to `.agents/.skills-companion-state.json` under `project_root`.
    pub fn path_in(project_root: &Path) -> PathBuf {
        project_root.join(".agents").join(".skills-companion-state.json")
    }

    /// Loads the state ledger, returning `StateLedger::default()` when absent.
    pub fn load(project_root: &Path) -> Result<Self, AppError> {
        let path = Self::path_in(project_root);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => {
                return Err(AppError::io(
                    format!("reading state ledger '{}'", path.display()),
                    e,
                ));
            }
        };

        let ledger: Self = serde_json::from_slice(&bytes)
            .map_err(|e| AppError::json(format!("parsing state ledger '{}'", path.display()), e))?;

        if ledger.version == 0 || ledger.version > CURRENT_LEDGER_VERSION {
            return Err(AppError::UnsupportedVersion {
                path,
                found: ledger.version,
                max_supported: CURRENT_LEDGER_VERSION,
            });
        }

        Ok(ledger)
    }

    /// Sorts and deduplicates per-skill `links` for deterministic JSON diffs.
    pub fn normalize(&mut self) {
        for skill in self.deployed.values_mut() {
            skill.links.sort();
            skill.links.dedup();
        }
    }

    /// Containment-checks `.agents/` and atomically writes `.agents/.skills-companion-state.json`.
    pub fn save(&self, project_root: &Path, protected: &[PathBuf]) -> Result<(), AppError> {
        let canonical_root = canonicalize_project_root(project_root)?;
        let agents_dir = project_root.join(".agents");
        ensure_dir_contained(&agents_dir, &canonical_root, protected)?;

        let path = Self::path_in(project_root);
        check_containment(&path, &canonical_root, protected)?;

        let mut normalized = self.clone();
        normalized.normalize();
        let mut json = serde_json::to_string_pretty(&normalized)
            .map_err(|e| AppError::json("serializing state ledger", e))?;
        json.push('\n');
        atomic_write_bytes(&path, json.as_bytes())
    }
}

/// Returns the current UTC timestamp formatted as RFC 3339 (e.g. `2026-12-02T01:00:00Z`).
pub fn now_utc_rfc3339() -> String {
    Timestamp::now().to_string()
}

/// Computes the SHA-256 hash of raw file bytes at `path`, or `Ok(None)` if absent.
pub fn snapshot_hash(path: &Path) -> Result<Option<[u8; 32]>, AppError> {
    config::snapshot_hash(path)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use crate::error::{AppError, HardBlocker};
    use crate::fs_ops::{CleanupOp, PendingCleanup};

    use super::{DeployedSkill, StateLedger, now_utc_rfc3339, snapshot_hash};

    #[test]
    fn ledger_empty_corrupt_version_and_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(&proj).unwrap();

        // Missing -> default
        assert_eq!(StateLedger::load(&proj).unwrap(), StateLedger::default());
        assert_eq!(snapshot_hash(&StateLedger::path_in(&proj)).unwrap(), None);

        // Corrupt JSON fails cleanly
        fs::create_dir_all(proj.join(".agents")).unwrap();
        fs::write(StateLedger::path_in(&proj), b"{not valid json").unwrap();
        assert!(matches!(
            StateLedger::load(&proj).unwrap_err(),
            AppError::Json { .. }
        ));

        // Unsupported version fails fast
        fs::write(StateLedger::path_in(&proj), br#"{"version": 42}"#).unwrap();
        assert!(matches!(
            StateLedger::load(&proj).unwrap_err(),
            AppError::UnsupportedVersion { found: 42, .. }
        ));

        // Older file omitting pending_cleanup defaults to []
        fs::write(
            StateLedger::path_in(&proj),
            br#"{"version":1,"deployed":{"a":{"content_hash":"sha256:00","deployed_at":"2026-12-02T01:00:00Z","links":[]}}}"#,
        )
        .unwrap();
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

        ledger.save(&proj, &[]).unwrap();
        assert!(snapshot_hash(&StateLedger::path_in(&proj)).unwrap().is_some());

        let reloaded = StateLedger::load(&proj).unwrap();
        assert_eq!(
            reloaded.deployed["rust-review"].links,
            vec![
                ".codex/skills/rust-review",
                ".cursor/skills/rust-review",
            ]
        );
        assert_eq!(reloaded.pending_cleanup.len(), 1);
    }

    #[test]
    fn ledger_pending_cleanup_rejects_invalid_op_and_traversal() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(proj.join(".agents")).unwrap();

        // Unknown op fails JSON deserialization
        fs::write(
            StateLedger::path_in(&proj),
            br#"{"version":1,"deployed":{},"pending_cleanup":[{"op":"evil","skill":"x","nonce":"0123456789abcdef"}]}"#,
        )
        .unwrap();
        assert!(matches!(
            StateLedger::load(&proj).unwrap_err(),
            AppError::Json { .. }
        ));

        // Traversal skill name deserializes cleanly and is caught by PendingCleanup::resolve_path
        fs::write(
            StateLedger::path_in(&proj),
            br#"{"version":1,"deployed":{},"pending_cleanup":[{"op":"del","skill":"../docs","nonce":"0123456789abcdef"}]}"#,
        )
        .unwrap();
        let loaded = StateLedger::load(&proj).unwrap();
        let err = loaded.pending_cleanup[0]
            .resolve_path(&proj, &[])
            .unwrap_err();
        assert!(matches!(err, HardBlocker::InvalidCleanupRecord { .. }));
    }
}
