//! Project root resolution and `.agent-env.toml` manifest codec.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::fs_ops::{
    atomic_write_bytes, canonicalize_project_root, check_containment, lexical_normalize,
};

/// Filename of the project selection manifest.
pub const MANIFEST_FILE_NAME: &str = ".agent-env.toml";
/// Highest manifest schema version this binary can read.
pub const CURRENT_MANIFEST_VERSION: u32 = 1;

const MANIFEST_HEADER: &str = "# Project-level presets, skill & MCP overrides, and enabled agents for agent-env.\n# Canonical copies (.agents/skills/) are always deployed for effectively enabled skills.\n";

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

/// Membership accepted by the project when a preset was enabled or refreshed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PresetMembership {
    pub skills: BTreeSet<String>,
    pub mcps: BTreeSet<String>,
}

impl From<&crate::preset::Preset> for PresetMembership {
    fn from(preset: &crate::preset::Preset) -> Self {
        Self {
            skills: preset.skills.clone(),
            mcps: preset.mcps.clone(),
        }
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub presets: BTreeMap<String, PresetMembership>,
    /// Explicit skill selections (`true`) and overrides (`false`).
    #[serde(default, skip_serializing_if = "ToggleMap::is_empty")]
    pub skills: ToggleMap,
    /// Explicit MCP server selections (`true`) and overrides (`false`).
    #[serde(default, skip_serializing_if = "ToggleMap::is_empty")]
    pub mcps: ToggleMap,
    /// Agent keys explicitly enabled for this project.
    #[serde(
        default,
        with = "enabled_agents",
        skip_serializing_if = "BTreeSet::is_empty"
    )]
    pub agents: BTreeSet<String>,
}

mod enabled_agents {
    use super::*;

    pub fn serialize<S: serde::Serializer>(
        keys: &BTreeSet<String>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_map(keys.iter().map(|key| (key, true)))
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeSet<String>, D::Error> {
        let entries = ToggleMap::deserialize(deserializer)?;
        Ok(entries.enabled_keys().map(str::to_owned).collect())
    }
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: default_version(),
            gitignore: true,
            presets: BTreeMap::new(),
            skills: ToggleMap::default(),
            mcps: ToggleMap::default(),
            agents: BTreeSet::new(),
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

    /// Check the selected folder before opening an interactive project. Only a missing
    /// file warrants initialization. A broken link or unreadable file is an error.
    pub fn exists_in(project_root: &Path) -> Result<bool> {
        let path = Self::path_in(project_root);
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                fs::metadata(&path)
                    .with_context(|| format!("checking manifest '{}'", path.display()))?;
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !project_root.is_dir() {
                    bail!("invalid project directory '{}'", project_root.display());
                }
                Ok(false)
            }
            Err(e) => Err(e).with_context(|| format!("checking manifest '{}'", path.display())),
        }
    }

    /// Creates an empty manifest without inspecting the host.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads `.agent-env.toml`, returning `None` if the file is absent.
    ///
    /// # Errors
    ///
    /// Rejects unreadable or malformed manifests, unknown top-level fields, and
    /// unsupported schema versions. Unknown selection keys inside tables are preserved.
    pub fn load(project_root: &Path) -> Result<Option<Self>> {
        let path = Self::path_in(project_root);
        let raw = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(e).with_context(|| format!("reading manifest '{}'", path.display()));
            }
        };

        let manifest: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse manifest '{}'", path.display()))?;

        if manifest.version == 0 || manifest.version > CURRENT_MANIFEST_VERSION {
            bail!(
                "unsupported schema version {} in '{}' (max supported: {}); please upgrade agent-env",
                manifest.version,
                path.display(),
                CURRENT_MANIFEST_VERSION
            );
        }

        for (name, preset) in &manifest.presets {
            if !crate::preset::valid_preset_name(name)
                || preset
                    .skills
                    .iter()
                    .any(|skill| crate::fs_ops::validate_skill_name(skill).is_err())
                || preset
                    .mcps
                    .iter()
                    .any(|server| !crate::mcp::valid_id(server))
            {
                bail!(
                    "invalid preset or member name in '{}' for preset {name:?}",
                    path.display()
                );
            }
        }

        Ok(Some(manifest))
    }

    /// Serializes this manifest to deterministic TOML text.
    ///
    /// `ToggleMap` uses `BTreeMap`, so keys are already deduplicated and sorted.
    pub fn to_toml_string(&self) -> Result<String> {
        let body = toml::to_string_pretty(self).context("failed to serialize manifest")?;
        Ok(format!("{MANIFEST_HEADER}{body}"))
    }

    /// Containment-checks and atomically writes `.agent-env.toml`.
    pub fn save(&self, project_root: &Path, protected: &[PathBuf]) -> Result<()> {
        let path = Self::path_in(project_root);
        let canonical_root = canonicalize_project_root(project_root)?;
        check_containment(&path, &canonical_root, protected).map_err(|b| anyhow!("{b}"))?;
        let content = self.to_toml_string()?;
        atomic_write_bytes(&path, content.as_bytes())
    }
}

/// Uses an explicit `--project` path or defaults to the current working directory.
///
/// # Errors
///
/// Returns an error if the explicit path is missing, inaccessible, or not a directory.
pub fn resolve_project_root(explicit: Option<&Path>, cwd: &Path) -> Result<PathBuf> {
    let Some(path) = explicit else {
        return Ok(cwd.to_path_buf());
    };
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        lexical_normalize(&cwd.join(path))
    };
    let metadata = fs::metadata(&candidate)
        .map_err(|error| anyhow!("invalid project root '{}': {error}", candidate.display()))?;
    if !metadata.is_dir() {
        bail!(
            "invalid project root '{}': path is not a directory",
            candidate.display()
        );
    }
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::{MANIFEST_FILE_NAME, Manifest, resolve_project_root};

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
            let msg = format!("{err:#}");
            assert!(msg.contains("invalid project root"), "{msg}");
            assert!(msg.contains(&invalid.display().to_string()), "{msg}");
        }
    }

    #[test]
    fn new_manifest_has_no_selections() {
        let manifest = Manifest::new();
        assert_eq!(manifest, Manifest::default());
        assert!(manifest.agents.is_empty());
        assert!(manifest.presets.is_empty());
        assert!(manifest.skills.is_empty());
        assert!(manifest.mcps.is_empty());
    }

    #[test]
    fn manifest_defaults_roundtrip_and_version_check() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(&proj).unwrap();

        assert!(Manifest::load(&proj).unwrap().is_none());
        assert!(!Manifest::path_in(&proj).exists());

        // Deterministic sorted keys and preservation of unknown items
        let mut m = Manifest::default();
        m.presets.insert("Rust".into(), Default::default());
        m.presets.insert("Alpha".into(), Default::default());
        m.skills.enable("zeta");
        m.skills.enable("unknown-skill");
        m.skills.enable("alpha");
        m.skills.disable("b");
        m.skills.disable("a");
        m.mcps.enable("local-search");
        m.mcps.disable("remote-search");
        m.agents.insert("cursor".into());
        m.agents.insert("codex".into());

        m.save(&proj, &[]).unwrap();
        let raw = fs::read_to_string(Manifest::path_in(&proj)).unwrap();
        assert!(raw.find("[presets.Alpha]").unwrap() < raw.find("[presets.Rust]").unwrap());
        assert!(raw.contains(
            "[skills]\na = false\nalpha = true\nb = false\nunknown-skill = true\nzeta = true"
        ));
        assert!(raw.contains("[mcps]\nlocal-search = true\nremote-search = false"));
        assert!(raw.contains("[agents]\ncodex = true\ncursor = true"));

        let reloaded = Manifest::load(&proj).unwrap().unwrap();
        assert_eq!(reloaded, m);
        assert_eq!(
            reloaded
                .presets
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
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
            reloaded.agents.iter().collect::<Vec<_>>(),
            vec!["codex", "cursor"]
        );
        assert!(reloaded.gitignore);

        // Unsupported version fails fast
        fs::write(Manifest::path_in(&proj), "version = 99\n").unwrap();
        let err = Manifest::load(&proj).unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("unsupported schema version 99"), "{msg}");
        assert!(msg.contains("max supported: 1"), "{msg}");
    }

    #[test]
    fn manifest_accepts_both_boolean_and_table_entries() {
        let tmp = TempDir::new().unwrap();
        let path = Manifest::path_in(tmp.path());
        fs::write(
            &path,
            r#"
version = 1

[presets.Rust]
skills = ["alpha", "beta"]
mcps = ["local"]

[presets.search]
mcps = ["remote"]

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

        let manifest = Manifest::load(tmp.path()).unwrap().unwrap();
        assert!(manifest.presets.contains_key("Rust"));
        assert!(manifest.presets.contains_key("search"));
        assert!(manifest.presets["Rust"].skills.contains("beta"));
        assert!(manifest.skills.is_enabled("alpha"));
        assert!(manifest.skills.is_disabled("beta"));
        assert!(manifest.skills.is_enabled("gamma"));
        assert!(manifest.mcps.is_enabled("local"));
        assert!(manifest.mcps.is_disabled("remote"));
        assert!(!manifest.agents.contains("codex"));
        assert!(manifest.agents.contains("cursor"));

        // Re-saving writes canonical boolean form
        manifest.save(tmp.path(), &[]).unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("[presets.search]"));
        assert!(saved.contains("beta = false"));
        assert!(saved.contains("gamma = true"));
        assert!(saved.contains("local = true"));
        assert!(!saved.contains("codex"));
        assert_eq!(Manifest::load(tmp.path()).unwrap().unwrap(), manifest);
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

        for invalid in [
            "[presets]\nRust = true",
            "[presets.Rust]\nenabled = false",
            "[presets.Rust]\nskills = ['../outside']",
            "[presets.Rust]\nmcps = ['bad/key']",
        ] {
            fs::write(&path, invalid).unwrap();
            assert!(Manifest::load(tmp.path()).is_err(), "{invalid}");
        }

        // Legacy [mcp] section is rejected
        fs::write(&path, "version = 1\n[mcp.mcp_servers]\nfoo = true\n").unwrap();
        let err = Manifest::load(tmp.path()).unwrap_err();
        assert!(format!("{err:#}").contains("failed to parse manifest"));

        // Unknown fields inside table entry are rejected
        fs::write(
            &path,
            "version = 1\n[skills]\nfoo = { enabled = true, extra = 1 }\n",
        )
        .unwrap();
        let err = Manifest::load(tmp.path()).unwrap_err();
        assert!(format!("{err:#}").contains("failed to parse manifest"));
    }
}
