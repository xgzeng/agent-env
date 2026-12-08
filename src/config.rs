//! Project root resolution and `.agent-env.toml` manifest codec.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::AppError;
use crate::fs_ops::{
    atomic_write_bytes, canonicalize_project_root, check_containment, lexical_normalize,
};

/// Filename of the project selection manifest.
pub const MANIFEST_FILE_NAME: &str = ".agent-env.toml";
/// Highest manifest schema version this binary can read.
pub const CURRENT_MANIFEST_VERSION: u32 = 1;

const MANIFEST_HEADER: &str = "# Project-level presets, skill & MCP overrides, and agent exclusions for agent-env.\n# Canonical copies (.agents/skills/) are always deployed for effectively enabled skills.\n";

/// A single item toggle in `.agent-env.toml`.
///
/// Accepts either boolean shorthand (`foo = true`) or a table
/// (`foo = { enabled = true }` / `[section.foo]\nenabled = true`) on load,
/// and serializes canonically as a boolean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToggleEntry {
    pub enabled: bool,
}

impl ToggleEntry {
    pub const ENABLED: Self = Self { enabled: true };
    pub const DISABLED: Self = Self { enabled: false };
}

impl From<bool> for ToggleEntry {
    fn from(enabled: bool) -> Self {
        Self { enabled }
    }
}

impl Serialize for ToggleEntry {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_bool(self.enabled)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawToggleTable {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawToggleEntry {
    Bool(bool),
    Table(RawToggleTable),
}

impl<'de> Deserialize<'de> for ToggleEntry {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        match RawToggleEntry::deserialize(deserializer)? {
            RawToggleEntry::Bool(enabled) => Ok(Self { enabled }),
            RawToggleEntry::Table(table) => Ok(Self {
                enabled: table.enabled,
            }),
        }
    }
}

/// Key-value table mapping item names or IDs to enabled/disabled state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToggleMap(pub BTreeMap<String, ToggleEntry>);

impl ToggleMap {
    /// Returns whether the table has no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns whether at least one entry is enabled (`true`).
    #[must_use]
    pub fn has_enabled(&self) -> bool {
        self.0.values().any(|entry| entry.enabled)
    }

    /// Returns the stored toggle state for `key`, if present.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<bool> {
        self.0.get(key).map(|entry| entry.enabled)
    }

    /// Returns `true` iff `key` is explicitly set to `true`.
    #[must_use]
    pub fn is_enabled(&self, key: &str) -> bool {
        self.get(key) == Some(true)
    }

    /// Returns `true` iff `key` is explicitly set to `false`.
    #[must_use]
    pub fn is_disabled(&self, key: &str) -> bool {
        self.get(key) == Some(false)
    }

    /// Returns `true` iff `key` has any explicit entry (`true` or `false`).
    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// Sets `key = true`.
    pub fn enable(&mut self, key: impl Into<String>) {
        self.0.insert(key.into(), ToggleEntry::ENABLED);
    }

    /// Sets `key = false`.
    pub fn disable(&mut self, key: impl Into<String>) {
        self.0.insert(key.into(), ToggleEntry::DISABLED);
    }

    /// Removes any explicit entry for `key`.
    pub fn remove(&mut self, key: &str) -> Option<bool> {
        self.0.remove(key).map(|entry| entry.enabled)
    }

    /// Removes all entries.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Retains only entries for which `f(key, enabled)` returns `true`.
    pub fn retain(&mut self, mut f: impl FnMut(&str, bool) -> bool) {
        self.0.retain(|key, entry| f(key.as_str(), entry.enabled));
    }

    /// Iterates over all keys set to `true` in deterministic sorted order.
    pub fn enabled_keys(&self) -> impl Iterator<Item = &str> {
        self.0
            .iter()
            .filter(|(_, entry)| entry.enabled)
            .map(|(key, _)| key.as_str())
    }

    /// Iterates over all keys set to `false` in deterministic sorted order.
    pub fn disabled_keys(&self) -> impl Iterator<Item = &str> {
        self.0
            .iter()
            .filter(|(_, entry)| !entry.enabled)
            .map(|(key, _)| key.as_str())
    }

    /// Iterates over all keys in deterministic sorted order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
}

/// Declarative project manifest stored at `<project-root>/.agent-env.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_gitignore")]
    pub gitignore: bool,
    /// Enabled presets shared across Skills and MCP.
    #[serde(default, skip_serializing_if = "ToggleMap::is_empty")]
    pub presets: ToggleMap,
    /// Explicit skill selections (`true`) and overrides (`false`).
    #[serde(default, skip_serializing_if = "ToggleMap::is_empty")]
    pub skills: ToggleMap,
    /// Explicit MCP server selections (`true`) and overrides (`false`).
    #[serde(default, skip_serializing_if = "ToggleMap::is_empty")]
    pub mcps: ToggleMap,
    /// Project-level agent exclusions (`false`).
    #[serde(default, skip_serializing_if = "ToggleMap::is_empty")]
    pub agents: ToggleMap,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: default_version(),
            gitignore: true,
            presets: ToggleMap::default(),
            skills: ToggleMap::default(),
            mcps: ToggleMap::default(),
            agents: ToggleMap::default(),
        }
    }
}

fn default_version() -> u32 {
    CURRENT_MANIFEST_VERSION
}

fn default_gitignore() -> bool {
    true
}

impl Manifest {
    /// Returns the path to `.agent-env.toml` under `project_root`.
    pub fn path_in(project_root: &Path) -> PathBuf {
        project_root.join(MANIFEST_FILE_NAME)
    }

    /// Loads `.agent-env.toml`, returning `Manifest::default()` when absent.
    ///
    /// # Errors
    ///
    /// Rejects unreadable or malformed manifests, unknown top-level fields, and
    /// unsupported schema versions. Unknown selection keys inside tables are preserved.
    pub fn load(project_root: &Path) -> Result<Self, AppError> {
        let path = Self::path_in(project_root);
        let raw = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => {
                return Err(AppError::io(
                    format!("reading manifest '{}'", path.display()),
                    e,
                ));
            }
        };

        let manifest: Self = toml::from_str(&raw).map_err(|source| AppError::ConfigParse {
            path: path.clone(),
            source,
        })?;

        if manifest.version == 0 || manifest.version > CURRENT_MANIFEST_VERSION {
            return Err(AppError::UnsupportedVersion {
                path,
                found: manifest.version,
                max_supported: CURRENT_MANIFEST_VERSION,
            });
        }

        Ok(manifest)
    }

    /// Normalizes the manifest in place before comparison or serialization.
    ///
    /// `ToggleMap` uses `BTreeMap`, so keys are already deduplicated and sorted.
    pub fn normalize(&mut self) {}

    /// Serializes a normalized copy of this manifest to deterministic TOML text.
    pub fn to_toml_string(&self) -> Result<String, AppError> {
        let mut normalized = self.clone();
        normalized.normalize();
        let body = toml::to_string_pretty(&normalized)?;
        Ok(format!("{MANIFEST_HEADER}{body}"))
    }

    /// Containment-checks and atomically writes `.agent-env.toml`.
    pub fn save(&self, project_root: &Path, protected: &[PathBuf]) -> Result<(), AppError> {
        let path = Self::path_in(project_root);
        let canonical_root = canonicalize_project_root(project_root)?;
        check_containment(&path, &canonical_root, protected)?;
        let content = self.to_toml_string()?;
        atomic_write_bytes(&path, content.as_bytes())
    }
}

/// Uses an explicit `--project` path or defaults to the current working directory.
///
/// # Errors
///
/// Returns an error if the explicit path is missing, inaccessible, or not a directory.
pub fn resolve_project_root(explicit: Option<&Path>, cwd: &Path) -> Result<PathBuf, AppError> {
    let Some(path) = explicit else {
        return Ok(cwd.to_path_buf());
    };
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        lexical_normalize(&cwd.join(path))
    };
    let metadata = fs::metadata(&candidate).map_err(|error| AppError::InvalidProjectRoot {
        path: candidate.clone(),
        reason: error.to_string(),
    })?;
    if !metadata.is_dir() {
        return Err(AppError::InvalidProjectRoot {
            path: candidate,
            reason: "path is not a directory".to_string(),
        });
    }
    Ok(candidate)
}

/// Computes the SHA-256 hash of raw file bytes at `path`, or `Ok(None)` if absent.
pub fn snapshot_hash(path: &Path) -> Result<Option<[u8; 32]>, AppError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(Sha256::digest(&bytes).into())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(AppError::io(
            format!("reading snapshot file '{}'", path.display()),
            e,
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use crate::error::AppError;

    use super::{MANIFEST_FILE_NAME, Manifest, resolve_project_root, snapshot_hash};

    #[test]
    fn resolve_project_root_uses_only_explicit_path_or_cwd() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("workspace");
        let git_root = root.join("repo");
        let manifest_root = git_root.join("packages/app");
        let nested = manifest_root.join("src/bin");
        let explicit_dir = tmp.path().join("explicit");

        fs::create_dir_all(git_root.join(".git")).unwrap();
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&explicit_dir).unwrap();

        assert_eq!(resolve_project_root(None, &nested).unwrap(), nested);

        let manifest = manifest_root.join(MANIFEST_FILE_NAME);
        fs::write(&manifest, "version = 1\n").unwrap();
        assert_eq!(resolve_project_root(None, &nested).unwrap(), nested);

        assert_eq!(
            resolve_project_root(Some(&explicit_dir), &nested).unwrap(),
            explicit_dir
        );
        assert_eq!(
            resolve_project_root(Some(std::path::Path::new("../..")), &nested).unwrap(),
            manifest_root
        );
        for invalid in [tmp.path().join("does-not-exist"), manifest] {
            let err = resolve_project_root(Some(&invalid), &nested).unwrap_err();
            assert!(matches!(err, AppError::InvalidProjectRoot { path, .. } if path == invalid));
        }
    }

    #[test]
    fn manifest_defaults_roundtrip_and_version_check() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(&proj).unwrap();

        // Missing file -> empty default
        let empty = Manifest::load(&proj).unwrap();
        assert_eq!(empty, Manifest::default());
        assert_eq!(empty.version, 1);
        assert_eq!(snapshot_hash(&Manifest::path_in(&proj)).unwrap(), None);

        // Deterministic sorted keys and preservation of unknown items
        let mut m = Manifest::default();
        m.presets.enable("Rust");
        m.presets.enable("Alpha");
        m.skills.enable("zeta");
        m.skills.enable("unknown-skill");
        m.skills.enable("alpha");
        m.skills.disable("b");
        m.skills.disable("a");
        m.mcps.enable("local-search");
        m.mcps.disable("remote-search");
        m.agents.disable("cursor");
        m.agents.disable("codex");

        m.save(&proj, &[]).unwrap();
        let raw = fs::read_to_string(Manifest::path_in(&proj)).unwrap();
        assert!(raw.contains("[presets]\nAlpha = true\nRust = true"));
        assert!(raw.contains(
            "[skills]\na = false\nalpha = true\nb = false\nunknown-skill = true\nzeta = true"
        ));
        assert!(raw.contains("[mcps]\nlocal-search = true\nremote-search = false"));
        assert!(raw.contains("[agents]\ncodex = false\ncursor = false"));

        let reloaded = Manifest::load(&proj).unwrap();
        assert_eq!(reloaded, m);
        assert_eq!(
            reloaded.presets.enabled_keys().collect::<Vec<_>>(),
            vec!["Alpha", "Rust"]
        );
        assert_eq!(
            reloaded.skills.enabled_keys().collect::<Vec<_>>(),
            vec!["alpha", "unknown-skill", "zeta"]
        );
        assert_eq!(
            reloaded.skills.disabled_keys().collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        assert_eq!(
            reloaded.mcps.enabled_keys().collect::<Vec<_>>(),
            vec!["local-search"]
        );
        assert_eq!(
            reloaded.mcps.disabled_keys().collect::<Vec<_>>(),
            vec!["remote-search"]
        );
        assert_eq!(
            reloaded.agents.disabled_keys().collect::<Vec<_>>(),
            vec!["codex", "cursor"]
        );
        assert!(reloaded.gitignore);

        // Unsupported version fails fast
        fs::write(Manifest::path_in(&proj), "version = 99\n").unwrap();
        let err = Manifest::load(&proj).unwrap_err();
        assert!(matches!(
            err,
            AppError::UnsupportedVersion {
                found: 99,
                max_supported: 1,
                ..
            }
        ));
    }

    #[test]
    fn manifest_accepts_both_boolean_and_table_entries() {
        let tmp = TempDir::new().unwrap();
        let path = Manifest::path_in(tmp.path());
        fs::write(
            &path,
            r#"
version = 1

[presets]
Rust = true
search = { enabled = true }

[presets.extra]
enabled = false

[skills]
alpha = true
beta = { enabled = false }

[skills.gamma]
enabled = true

[mcps]
local = { enabled = true }
remote = false

[agents]
codex = { enabled = false }
cursor = true
"#,
        )
        .unwrap();

        let manifest = Manifest::load(tmp.path()).unwrap();
        assert!(manifest.presets.is_enabled("Rust"));
        assert!(manifest.presets.is_enabled("search"));
        assert!(manifest.presets.is_disabled("extra"));
        assert!(manifest.skills.is_enabled("alpha"));
        assert!(manifest.skills.is_disabled("beta"));
        assert!(manifest.skills.is_enabled("gamma"));
        assert!(manifest.mcps.is_enabled("local"));
        assert!(manifest.mcps.is_disabled("remote"));
        assert!(manifest.agents.is_disabled("codex"));
        assert!(!manifest.agents.is_disabled("cursor"));

        // Re-saving writes canonical boolean form
        manifest.save(tmp.path(), &[]).unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("search = true"));
        assert!(saved.contains("beta = false"));
        assert!(saved.contains("gamma = true"));
        assert!(saved.contains("local = true"));
        assert!(saved.contains("codex = false"));
        assert_eq!(Manifest::load(tmp.path()).unwrap(), manifest);
    }

    #[test]
    fn manifest_omits_empty_sections_and_rejects_legacy_or_invalid_fields() {
        let tmp = TempDir::new().unwrap();
        let path = Manifest::path_in(tmp.path());

        let mut manifest = Manifest::default();
        manifest.skills.enable("rust");
        manifest.save(tmp.path(), &[]).unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("version = 1"));
        assert!(saved.contains("[skills]\nrust = true"));
        assert!(!saved.contains("[presets]"));
        assert!(!saved.contains("[mcps]"));
        assert!(!saved.contains("[agents]"));

        // Legacy [mcp] section is rejected
        fs::write(&path, "version = 1\n[mcp.servers]\nfoo = true\n").unwrap();
        assert!(matches!(
            Manifest::load(tmp.path()),
            Err(AppError::ConfigParse { .. })
        ));

        // Unknown fields inside table entry are rejected
        fs::write(
            &path,
            "version = 1\n[skills]\nfoo = { enabled = true, extra = 1 }\n",
        )
        .unwrap();
        assert!(matches!(
            Manifest::load(tmp.path()),
            Err(AppError::ConfigParse { .. })
        ));
    }
}
