//! Fingerprint-only MCP ownership data and interrupted-write classification.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::agent::AgentAdapter;
use crate::fs_ops::ProjectLock;
use crate::project_state::{self, Section};

use super::registry::valid_id;

/// Project-relative path to private MCP state.
pub const STATE_PATH: &str = ProjectLock::REL_PATH;

/// Prefix reserved for MCP native staging filenames.
pub const STAGING_PREFIX: &str = ".agent-env-mcp-stage.";

const STATE_VERSION: u32 = 1;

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

/// Ownership to record when a native transition is confirmed to have completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ownership {
    /// Own the entry with this deployed connection fingerprint.
    Managed(Fingerprint),
    /// Remove ownership for the entry.
    Removed,
}

/// An entry change recorded before its native file is replaced.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    /// Observed state immediately before the proposed write.
    pub before: EntryState,
    /// Expected state after the write.
    pub after: EntryState,
    /// Ownership to finalize on a matching after state.
    pub ownership: Ownership,
    /// Whether the user confirmed this exact change.
    pub approved: bool,
}

impl Transition {
    /// Classifies a live entry for dry run, recovery, or conflict reporting.
    #[must_use]
    pub fn classify(&self, live: EntryState) -> Recovery {
        if live == self.after {
            Recovery::Completed(self.ownership)
        } else if live == self.before {
            Recovery::Pending
        } else {
            Recovery::Conflict
        }
    }

    /// Checks approval for another plan for the same native path and server ID.
    #[must_use]
    pub fn approves(&self, candidate: &Self, live: EntryState) -> bool {
        self.approved
            && live == self.before
            && self.before == candidate.before
            && self.after == candidate.after
            && self.ownership == candidate.ownership
    }
}

/// Classification of the entry as inspected against the pending journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    /// The native write landed and this ownership can be used for planning.
    Completed(Ownership),
    /// The live entry still matches the before state. Replan against current inputs.
    Pending,
    /// The live entry matches neither state. Preserve it and surface a blocker.
    Conflict,
}

/// Filesystem identity recorded before any staging contents are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileIdentity {
    /// Device containing the staging file.
    #[serde(with = "file_id")]
    pub device: u64,
    /// Inode number identifying the staging file on the device.
    #[serde(with = "file_id")]
    pub inode: u64,
}

// TOML integers are signed. Decimal strings represent the full range of filesystem IDs.
mod file_id {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub(super) fn serialize<S: Serializer>(id: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(id)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(D::Error::custom)
    }
}

/// Reserved staging file with optional verified identity after exclusive creation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Staging {
    /// Reserved sibling filename, checked on load and before use.
    pub filename: String,
    /// Present after creation and before writing potentially sensitive content.
    pub identity: Option<FileIdentity>,
}

impl Staging {
    /// Returns whether a candidate has the reserved staging filename shape.
    #[must_use]
    pub fn is_reserved_filename(filename: &str) -> bool {
        filename.strip_prefix(STAGING_PREFIX).is_some_and(|suffix| {
            suffix.len() == 16 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    }
}

/// Pending record for one atomic native file replacement.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingFile {
    /// Unresolved entry transitions indexed by stable server ID.
    pub entries: BTreeMap<String, Transition>,
    /// Staging record retained until verified cleanup or successful replacement.
    pub staging: Option<Staging>,
}

/// Per-project fingerprint-only ownership and recovery state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    version: u32,
    /// Last known deployed connection fingerprints per agent key and server ID.
    pub owned: BTreeMap<String, BTreeMap<String, Fingerprint>>,
    /// Pending transitions grouped by agent key.
    pub pending: BTreeMap<String, PendingFile>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            owned: BTreeMap::new(),
            pending: BTreeMap::new(),
        }
    }
}

impl State {
    /// Reads local state, treating an absent state file as empty.
    ///
    /// # Errors
    ///
    /// Reports unsafe paths, unreadable state, invalid records, and unsupported versions.
    pub fn load(root: &Path, protected: &[PathBuf]) -> Result<Self> {
        Self::read_snapshot(root, protected).map(|(state, _)| state)
    }

    pub(crate) fn read_snapshot(
        root: &Path,
        protected: &[PathBuf],
    ) -> Result<(Self, Option<Fingerprint>)> {
        match project_state::read_section(root, protected, Section::Mcp)? {
            Some(section) => {
                let snapshot = Fingerprint::from_bytes(section.to_string().as_bytes());
                Ok((
                    Self::decode(&root.join(STATE_PATH), section)?,
                    Some(snapshot),
                ))
            }
            None => Ok((Self::default(), None)),
        }
    }

    /// Writes MCP ownership and recovery state under the acquired project lock.
    pub fn save(&self, lock: &ProjectLock, protected: &[PathBuf]) -> Result<()> {
        project_state::write_section(lock, protected, Section::Mcp, self)
    }

    /// Decodes a captured state snapshot without exposing diagnostic excerpts.
    ///
    /// # Errors
    ///
    /// Rejects invalid records and unknown versions.
    fn decode(path: &Path, section: toml::Table) -> Result<Self> {
        let invalid =
            |reason: &'static str| anyhow!("invalid MCP state '{}': {reason}", path.display());
        let state: Self = section
            .try_into()
            .map_err(|_| invalid("invalid state structure"))?;
        if state.version != STATE_VERSION {
            bail!(
                "unsupported schema version {} in '{}' (max supported: {}); please upgrade agent-env",
                state.version,
                path.display(),
                STATE_VERSION
            );
        }
        if state
            .owned
            .keys()
            .chain(state.pending.keys())
            .any(|agent| !crate::agent::find(agent).is_some_and(AgentAdapter::supports_mcp))
        {
            return Err(invalid("unknown MCP target agent"));
        }
        if state
            .owned
            .values()
            .any(|entries| entries.keys().any(|id| !valid_id(id)))
        {
            return Err(invalid("invalid owned server ID"));
        }
        for pending in state.pending.values() {
            if let Some(staging) = &pending.staging
                && !Staging::is_reserved_filename(&staging.filename)
            {
                return Err(invalid("invalid staging filename"));
            }
            for (id, entry) in &pending.entries {
                let consistent = matches!(
                    (entry.after, entry.ownership),
                    (EntryState::Absent, Ownership::Removed)
                        | (EntryState::Present(_), Ownership::Managed(_))
                );
                if !valid_id(id) || !consistent || entry.before == entry.after {
                    return Err(invalid("invalid pending entry transition"));
                }
            }
        }
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{EntryState, Fingerprint, Ownership, Recovery, State, Transition};

    #[test]
    fn classifies_each_entry_and_binds_approval_to_the_exact_change() {
        let old = Fingerprint::from_value(&json!({"url": "https://old.example"}));
        let new = Fingerprint::from_value(&json!({"url": "https://new.example"}));
        let edited = Fingerprint::from_value(&json!({"url": "https://edited.example"}));
        let transition = Transition {
            before: EntryState::Present(old),
            after: EntryState::Present(new),
            ownership: Ownership::Managed(new),
            approved: true,
        };
        assert_eq!(
            transition.classify(transition.after),
            Recovery::Completed(Ownership::Managed(new))
        );
        assert_eq!(transition.classify(transition.before), Recovery::Pending);
        assert_eq!(
            transition.classify(EntryState::Present(edited)),
            Recovery::Conflict
        );
        assert!(transition.approves(&transition, transition.before));
        assert!(!transition.approves(&transition, EntryState::Absent));
        let changed = Transition {
            after: EntryState::Present(edited),
            ..transition.clone()
        };
        assert!(!transition.approves(&changed, transition.before));
    }

    #[test]
    fn journal_bytes_contain_no_entry_values_and_errors_hide_parse_details() {
        let secret = "fixture-do-not-print";
        let managed = Fingerprint::from_value(&json!({"headers": {"Authorization": secret}}));
        let mut state = State::default();
        state
            .owned
            .entry("codex".into())
            .or_default()
            .insert("test".into(), managed);
        let contents = toml::to_string(&state).unwrap();
        assert!(!contents.contains(secret));
        assert_eq!(
            State::decode(Path::new(".agent-env.lock"), contents.parse().unwrap()).unwrap(),
            state
        );
        let invalid = format!(r#"version = "{secret}""#).parse().unwrap();
        let err = State::decode(Path::new(".agent-env.lock"), invalid).unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("invalid MCP state"), "{msg}");
        assert!(!msg.contains(secret));
    }

    #[test]
    fn rejects_staging_path_traversal() {
        let data = r#"version = 1
[owned]
[pending.codex.entries]
[pending.codex.staging]
filename = "../config.toml"
"#;
        let err = State::decode(Path::new(".agent-env.lock"), data.parse().unwrap()).unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("invalid MCP state"), "{msg}");
        assert!(msg.contains("invalid staging filename"), "{msg}");
    }
}
