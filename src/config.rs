//! Project root resolution and `.skills-companion.toml` manifest codec.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::AppError;
use crate::fs_ops::{
    atomic_write_bytes, canonicalize_project_root, check_containment, lexical_normalize,
};

/// Filename of the project selection manifest.
pub const MANIFEST_FILE_NAME: &str = ".skills-companion.toml";
/// Highest manifest schema version this binary can read.
pub const CURRENT_MANIFEST_VERSION: u32 = 2;

const LEGACY_MANIFEST_VERSION: u32 = 1;
const MCP_MANIFEST_VERSION: u32 = 2;

const MANIFEST_HEADER: &str = "# Project-level presets, skill overrides & agent exclusions for skills-companion.\n# Canonical copies (.agents/skills/) are always deployed for effectively enabled skills.\n";

/// Enabled preset names for skills or stable preset IDs for MCP.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetsConfig {
    #[serde(default)]
    pub enabled: Vec<String>,
}

/// `[skills]` section of `.skills-companion.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillsConfig {
    #[serde(default)]
    pub enabled: Vec<String>,
    #[serde(default)]
    pub disabled: Vec<String>,
}

/// `[agents]` section of `.skills-companion.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentsConfig {
    #[serde(default)]
    pub disabled: Vec<String>,
}

/// Direct server selections and overrides in `[mcp.servers]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServersConfig {
    /// Server IDs explicitly selected by the project.
    #[serde(default)]
    pub enabled: Vec<String>,
    /// Server IDs excluded regardless of direct or preset selection.
    #[serde(default)]
    pub disabled: Vec<String>,
}

/// Project MCP selections stored by stable ID.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpConfig {
    /// Enabled preset IDs in `[mcp.presets]`.
    #[serde(default)]
    pub presets: PresetsConfig,
    /// Server selections in `[mcp.servers]`.
    #[serde(default)]
    pub servers: McpServersConfig,
}

impl McpConfig {
    /// Returns whether the project has no stored MCP selections or overrides.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.presets.enabled.is_empty()
            && self.servers.enabled.is_empty()
            && self.servers.disabled.is_empty()
    }
}

/// Declarative project manifest stored at `<project-root>/.skills-companion.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_gitignore")]
    pub gitignore: bool,
    #[serde(default)]
    pub presets: PresetsConfig,
    #[serde(default)]
    pub skills: SkillsConfig,
    #[serde(default)]
    pub agents: AgentsConfig,
    /// MCP selections, omitted when empty.
    #[serde(default, skip_serializing_if = "McpConfig::is_empty")]
    pub mcp: McpConfig,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: default_version(),
            gitignore: true,
            presets: PresetsConfig::default(),
            skills: SkillsConfig::default(),
            agents: AgentsConfig::default(),
            mcp: McpConfig::default(),
        }
    }
}

fn default_version() -> u32 {
    LEGACY_MANIFEST_VERSION
}

fn default_gitignore() -> bool {
    true
}

impl Manifest {
    /// Returns the path to `.skills-companion.toml` under `project_root`.
    pub fn path_in(project_root: &Path) -> PathBuf {
        project_root.join(MANIFEST_FILE_NAME)
    }

    /// Loads `.skills-companion.toml`, returning `Manifest::default()` when absent.
    ///
    /// # Errors
    ///
    /// Rejects unreadable or malformed manifests, unsupported schema versions, and
    /// MCP selections in v1 manifests. Unknown selection IDs are preserved.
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
        if manifest.version < MCP_MANIFEST_VERSION && !manifest.mcp.is_empty() {
            return Err(AppError::McpSelectionsRequireVersionTwo { path });
        }

        Ok(manifest)
    }

    /// Sorts and deduplicates IDs and upgrades v1 when MCP selections are present.
    pub fn normalize(&mut self) {
        sort_dedup(&mut self.presets.enabled);
        sort_dedup(&mut self.skills.enabled);
        sort_dedup(&mut self.skills.disabled);
        sort_dedup(&mut self.agents.disabled);
        sort_dedup(&mut self.mcp.presets.enabled);
        sort_dedup(&mut self.mcp.servers.enabled);
        sort_dedup(&mut self.mcp.servers.disabled);
        if self.version == LEGACY_MANIFEST_VERSION && !self.mcp.is_empty() {
            self.version = MCP_MANIFEST_VERSION;
        }
    }

    /// Serializes a normalized copy of this manifest to deterministic TOML text.
    pub fn to_toml_string(&self) -> Result<String, AppError> {
        let mut normalized = self.clone();
        normalized.normalize();
        let body = toml::to_string_pretty(&normalized)?;
        Ok(format!("{MANIFEST_HEADER}{body}"))
    }

    /// Containment-checks and atomically writes `.skills-companion.toml`.
    pub fn save(&self, project_root: &Path, protected: &[PathBuf]) -> Result<(), AppError> {
        let path = Self::path_in(project_root);
        let canonical_root = canonicalize_project_root(project_root)?;
        check_containment(&path, &canonical_root, protected)?;
        let content = self.to_toml_string()?;
        atomic_write_bytes(&path, content.as_bytes())
    }
}

fn sort_dedup(vec: &mut Vec<String>) {
    vec.sort();
    vec.dedup();
}

/// Resolves `project_root` in strict priority order (`02_DESIGN.md §3.1`):
/// 1. Explicit `--project <PATH>` CLI flag (errors if missing or not a directory).
/// 2. Nearest ancestor directory (walking upward from `cwd`, inclusive) containing `.skills-companion.toml`.
/// 3. Nearest Git repository root (walking upward from `cwd`, inclusive, for `.git` dir or worktree file).
/// 4. `cwd`.
pub fn resolve_project_root(explicit: Option<&Path>, cwd: &Path) -> Result<PathBuf, AppError> {
    if let Some(p) = explicit {
        let candidate = if p.is_absolute() {
            p.to_path_buf()
        } else {
            lexical_normalize(&cwd.join(p))
        };
        let meta = fs::metadata(&candidate).map_err(|e| AppError::InvalidProjectRoot {
            path: candidate.clone(),
            reason: e.to_string(),
        })?;
        if !meta.is_dir() {
            return Err(AppError::InvalidProjectRoot {
                path: candidate,
                reason: "path is not a directory".to_string(),
            });
        }
        return Ok(candidate);
    }

    for ancestor in cwd.ancestors() {
        if ancestor.join(MANIFEST_FILE_NAME).is_file() {
            return Ok(ancestor.to_path_buf());
        }
    }

    for ancestor in cwd.ancestors() {
        if fs::symlink_metadata(ancestor.join(".git")).is_ok() {
            return Ok(ancestor.to_path_buf());
        }
    }

    Ok(cwd.to_path_buf())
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
    fn resolve_project_root_follows_four_step_priority() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("workspace");
        let git_root = root.join("repo");
        let manifest_root = git_root.join("packages/app");
        let nested = manifest_root.join("src/bin");
        let explicit_dir = tmp.path().join("explicit");

        fs::create_dir_all(git_root.join(".git")).unwrap();
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&explicit_dir).unwrap();

        // Step 4: fallback to cwd when neither .git nor manifest exists
        let plain = tmp.path().join("plain/sub");
        fs::create_dir_all(&plain).unwrap();
        assert_eq!(resolve_project_root(None, &plain).unwrap(), plain);

        // Step 3: nearest .git root
        assert_eq!(resolve_project_root(None, &nested).unwrap(), git_root);

        // Step 2: nearest .skills-companion.toml overrides .git root
        fs::write(manifest_root.join(MANIFEST_FILE_NAME), "version = 1\n").unwrap();
        assert_eq!(resolve_project_root(None, &nested).unwrap(), manifest_root);

        // Step 1: explicit --project overrides everything and validates directory
        assert_eq!(
            resolve_project_root(Some(&explicit_dir), &nested).unwrap(),
            explicit_dir
        );
        let missing = tmp.path().join("does-not-exist");
        let err = resolve_project_root(Some(&missing), &nested).unwrap_err();
        assert!(matches!(err, AppError::InvalidProjectRoot { .. }));
    }

    #[test]
    fn manifest_defaults_normalization_roundtrip_and_version_check() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(&proj).unwrap();

        // Missing file -> empty default
        let empty = Manifest::load(&proj).unwrap();
        assert_eq!(empty, Manifest::default());
        assert_eq!(empty.version, 1);
        assert_eq!(snapshot_hash(&Manifest::path_in(&proj)).unwrap(), None);

        // Unsorted duplicates normalize deterministically on save and preserve unknown items
        let mut m = Manifest {
            version: 1,
            gitignore: true,
            ..Manifest::default()
        };
        m.presets.enabled = vec!["Rust".into(), "Alpha".into(), "Rust".into()];
        m.skills.enabled = vec!["zeta".into(), "unknown-skill".into(), "alpha".into()];
        m.skills.disabled = vec!["b".into(), "a".into(), "b".into()];
        m.agents.disabled = vec!["cursor".into(), "codex".into(), "cursor".into()];

        m.save(&proj, &[]).unwrap();
        let h1 = snapshot_hash(&Manifest::path_in(&proj)).unwrap();
        assert!(h1.is_some());

        let reloaded = Manifest::load(&proj).unwrap();
        assert_eq!(reloaded.presets.enabled, vec!["Alpha", "Rust"]);
        assert_eq!(
            reloaded.skills.enabled,
            vec!["alpha", "unknown-skill", "zeta"]
        );
        assert_eq!(reloaded.skills.disabled, vec!["a", "b"]);
        assert_eq!(reloaded.agents.disabled, vec!["codex", "cursor"]);
        assert!(reloaded.gitignore);

        // Unsupported version fails fast
        fs::write(Manifest::path_in(&proj), "version = 99\n").unwrap();
        let err = Manifest::load(&proj).unwrap_err();
        assert!(matches!(
            err,
            AppError::UnsupportedVersion {
                found: 99,
                max_supported: 2,
                ..
            }
        ));
    }

    #[test]
    fn versionless_skill_manifest_stays_v1_and_omits_mcp_tables() {
        let tmp = TempDir::new().unwrap();
        let path = Manifest::path_in(tmp.path());
        fs::write(&path, "[skills]\nenabled = ['rust']\n").unwrap();

        let mut manifest = Manifest::load(tmp.path()).unwrap();
        manifest.skills.enabled.push("review".into());
        manifest.save(tmp.path(), &[]).unwrap();

        let saved = fs::read_to_string(path).unwrap();
        assert!(saved.contains("version = 1"));
        assert!(!saved.contains("[mcp"));
        assert_eq!(
            Manifest::load(tmp.path()).unwrap().skills.enabled,
            ["review", "rust"]
        );
    }

    #[test]
    fn first_mcp_selection_upgrades_and_empty_cleanup_retains_v2() {
        let tmp = TempDir::new().unwrap();
        let mut manifest = Manifest::default();
        manifest.mcp.presets.enabled = vec!["tools".into(), "tools".into()];
        manifest.mcp.servers.enabled = vec!["zeta".into(), "alpha".into(), "zeta".into()];
        manifest.mcp.servers.disabled = vec!["missing".into(), "missing".into()];
        manifest.save(tmp.path(), &[]).unwrap();

        let mut saved = Manifest::load(tmp.path()).unwrap();
        assert_eq!(saved.version, 2);
        assert_eq!(saved.mcp.presets.enabled, ["tools"]);
        assert_eq!(saved.mcp.servers.enabled, ["alpha", "zeta"]);
        assert_eq!(saved.mcp.servers.disabled, ["missing"]);

        saved.mcp = Default::default();
        saved.save(tmp.path(), &[]).unwrap();
        assert_eq!(Manifest::load(tmp.path()).unwrap(), saved);
    }

    #[test]
    fn v1_rejects_nonempty_mcp_selections() {
        let tmp = TempDir::new().unwrap();
        for version in ["", "version = 1\n"] {
            fs::write(
                Manifest::path_in(tmp.path()),
                format!("{version}[mcp.servers]\ndisabled = ['missing']\n"),
            )
            .unwrap();
            assert!(matches!(
                Manifest::load(tmp.path()),
                Err(AppError::McpSelectionsRequireVersionTwo { .. })
            ));
        }
    }
}
