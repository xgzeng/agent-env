//! Deployment state ledger codec (`.agent-env.state.toml`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{mcp::journal::State, paths};
use crate::fs_ops::{ProjectLock, generate_nonce_hex16, sync_directory};
use anyhow::{Result, anyhow, bail};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt};

pub const PROJECT_STATE_FILE: &str = ".agent-env.state.toml";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeploymentState {
    version: u32,
    #[serde(default)]
    pub skills: StateLedger,
    #[serde(default)]
    pub mcp: State,
}

impl DeploymentState {
    pub fn load(root: &Path, protected: &[PathBuf]) -> Result<Self> {
        let Some(bytes) = paths::read_project_file(root, Path::new(PROJECT_STATE_FILE), protected)?
        else {
            return Ok(Self {
                version: 1,
                skills: StateLedger::default(),
                mcp: State::default(),
            });
        };
        let invalid = || {
            anyhow!(
                "invalid project state '{}'",
                root.join(PROJECT_STATE_FILE).display()
            )
        };
        let state: Self = toml::from_str(std::str::from_utf8(&bytes).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
        if state.version != 1 {
            bail!(
                "unsupported schema version {} in {PROJECT_STATE_FILE}",
                state.version
            );
        }
        state.mcp.validate()?;
        Ok(state)
    }

    pub fn save(&self, lock: &ProjectLock, protected: &[PathBuf]) -> Result<()> {
        let root = lock.project_root();
        let path = paths::checked_file_path(root, Path::new(PROJECT_STATE_FILE), protected)?;
        let temp = root.join(format!(
            "{PROJECT_STATE_FILE}.tmp.{}",
            generate_nonce_hex16()
        ));
        let bytes = toml::to_string(self)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        let result = (|| -> Result<()> {
            file.write_all(bytes.as_bytes())?;
            file.sync_all()?;
            fs::rename(&temp, path)?;
            sync_directory(root)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
}

/// Per-skill deployment metadata recorded in `.agent-env.state.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployedSkill {
    pub content_hash: String,
    pub deployed_at: String,
    #[serde(default)]
    pub links: Vec<String>,
}

/// Skill deployments in the private project state.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateLedger {
    #[serde(default)]
    pub deployed: BTreeMap<String, DeployedSkill>,
}
impl StateLedger {
    pub fn path_in(root: &Path) -> PathBuf {
        root.join(PROJECT_STATE_FILE)
    }
    pub fn load(root: &Path) -> Result<Self> {
        Ok(DeploymentState::load(root, &[])?.skills)
    }
    /// Sorts and deduplicates per-skill `links` for deterministic TOML diffs.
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
        let mut state = DeploymentState::load(lock.project_root(), protected)?;
        state.skills = normalized;
        state.save(lock, protected)
    }
}

/// Returns the current UTC timestamp formatted as RFC 3339 (e.g. `2026-12-02T01:00:00Z`).
pub fn now_utc_rfc3339() -> String {
    Timestamp::now().to_string()
}

#[test]
fn state_is_atomic_and_separate_from_the_advisory_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let crate::fs_ops::LockOutcome::Acquired(lock) = ProjectLock::try_acquire(root, &[]).unwrap()
    else {
        panic!("fixture lock blocked")
    };
    let path = StateLedger::path_in(root);
    assert_eq!(StateLedger::load(root).unwrap(), StateLedger::default());
    let mut ledger = StateLedger::default();
    ledger.deployed.insert(
        "sample".into(),
        DeployedSkill {
            content_hash: "hash".into(),
            deployed_at: now_utc_rfc3339(),
            links: vec!["link".into(), "link".into()],
        },
    );
    ledger.save(&lock, &[]).unwrap();
    assert_eq!(
        StateLedger::load(root).unwrap().deployed["sample"].links,
        ["link"]
    );
    assert!(fs::read(lock.path()).unwrap().is_empty());
    for bad in [
        "invalid secret",
        "version = 2",
        "version = 1\n[mcp.owned.unknown]",
    ] {
        fs::write(&path, bad).unwrap();
        assert!(
            !StateLedger::load(root)
                .unwrap_err()
                .to_string()
                .contains("secret")
        );
        assert!(ledger.save(&lock, &[]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), bad);
    }
}
