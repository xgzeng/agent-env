//! Fingerprint-only MCP ownership data and interrupted-write classification.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::agent::AgentAdapter;
use crate::fs_ops::ProjectLock;
use crate::project::ledger::DeploymentState;

use crate::mcp::valid_id;

/// Project-relative path to private MCP state.
pub const STATE_PATH: &str = crate::project::ledger::PROJECT_STATE_FILE;

/// Prefix reserved for MCP native staging filenames.
pub const STAGING_PREFIX: &str = ".agent-env-mcp-stage.";

/// SHA-256 fingerprint of canonical parsed entry data or owned connection fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    /// Hashes a captured file or canonical serialized entry.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }

    /// Hashes parsed native configuration using deterministic JSON object key order.
    #[must_use]
    pub fn from_value(value: &serde_json::Value) -> Self {
        Self::from_bytes(value.to_string().as_bytes())
    }
}

/// Whole-entry fingerprint or explicit absence in a native configuration file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryState {
    /// No entry exists under the server ID.
    Absent,
    /// The hash of a complete parsed entry.
    Present(Fingerprint),
}

impl EntryState {
    pub fn fingerprint(self) -> Option<Fingerprint> {
        match self {
            Self::Absent => None,
            Self::Present(hash) => Some(hash),
        }
    }
}

/// The observed whole entry binds review to local edits. The target hashes only
/// connection fields so preserved tool settings do not prevent recovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingWrite {
    pub before: EntryState,
    pub after: EntryState,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnedEntry {
    pub deployed: Option<Fingerprint>,
    pub pending: Option<PendingWrite>,
}

impl OwnedEntry {
    pub fn conflicted(self, full: EntryState, connection: Option<Fingerprint>) -> bool {
        self.pending.is_some_and(|write| {
            connection != write.after.fingerprint()
                && connection != self.deployed
                && full != write.before
        })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    #[serde(default)]
    pub owned: BTreeMap<String, BTreeMap<String, OwnedEntry>>,
}

impl State {
    pub fn load(root: &Path, protected: &[PathBuf]) -> Result<Self> {
        Ok(DeploymentState::load(root, protected)?.mcp)
    }
    pub fn save(&self, lock: &ProjectLock, protected: &[PathBuf]) -> Result<()> {
        self.validate()?;
        let mut state = DeploymentState::load(lock.project_root(), protected)?;
        state.mcp.clone_from(self);
        state.save(lock, protected)
    }
    pub(crate) fn validate(&self) -> Result<()> {
        for (agent, entries) in &self.owned {
            if !crate::agent::find(agent).is_some_and(AgentAdapter::supports_mcp) {
                bail!("invalid MCP state: unknown MCP target agent");
            }
            for (id, entry) in entries {
                if !valid_id(id) || (entry.deployed.is_none() && entry.pending.is_none()) {
                    bail!("invalid MCP ownership record");
                }
            }
        }
        Ok(())
    }
}
