//! Read-only Skills Manager pre-flight checks and sequential `skills-manager-cli --json` loader.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

/// Complete catalog loaded from `skills-manager-cli --json skills list`
/// paired with host-detected built-in agent keys.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    #[serde(default)]
    pub installed_agents: BTreeSet<String>,
    pub skills: Vec<SkillInfo>,
}

impl Catalog {
    /// Creates a catalog containing only host-detected installed agents (for workflows that skip skills).
    #[must_use]
    pub fn detect_agents_only() -> Self {
        Self {
            installed_agents: crate::agent::detect_installed(),
            skills: Vec::new(),
        }
    }

    /// Returns protected Skills Manager and global agent paths that project operations must never overlap.
    pub fn protected_paths(&self, home: Option<&Path>) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(h) = home {
            out.push(h.join(".skills-manager"));
            out.extend(crate::agent::protected_global_dirs(h));
        }
        for skill in &self.skills {
            if !skill.path.as_os_str().is_empty() {
                out.push(skill.path.clone());
            }
        }
        out
    }

    /// Returns [`Self::protected_paths`] using the process `HOME` environment variable.
    #[must_use]
    pub fn default_protected_paths(&self) -> Vec<PathBuf> {
        let home = env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from);
        self.protected_paths(home.as_deref())
    }

    /// Finds a skill in the central catalog by exact name.
    pub fn find_skill(&self, name: &str) -> Option<&SkillInfo> {
        self.skills.iter().find(|s| s.name == name)
    }
}

/// Central skill entry from `skills-manager-cli --json skills list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInfo {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub path: PathBuf,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub source_type: Option<String>,
    #[serde(default)]
    pub source_ref: Option<String>,
    #[serde(default)]
    pub deployed_to: Vec<String>,
}

/// Preset definition read on-demand from Skills Manager for import into `registry.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPreset {
    pub name: String,
    pub description: Option<String>,
    pub skills: BTreeSet<String>,
}

#[derive(Debug, Deserialize)]
struct RawSkillsManagerPreset {
    #[serde(default)]
    id: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawSkillsManagerSkillRef {
    name: String,
    #[serde(default)]
    preset_ids: Vec<String>,
    #[serde(default)]
    presets: Vec<String>,
}

fn default_true() -> bool {
    true
}

/// Resolves the `skills-manager-cli` binary path in strict priority order:
/// 1. Explicit `--skills-manager-cli` flag
/// 2. `SKILLS_MANAGER_CLI` environment variable (if non-empty)
/// 3. Default `$HOME/.skills-manager/bin/skills-manager-cli`
pub fn resolve_cli_path(cli_override: Option<&Path>, home: &Path) -> PathBuf {
    let env_val = env::var_os("SKILLS_MANAGER_CLI").filter(|v| !v.is_empty());
    let env_path = env_val.map(PathBuf::from);
    resolve_cli_path_with_env(cli_override, env_path.as_deref(), home)
}

/// Pure testable variant of [`resolve_cli_path`] taking an explicit env override.
pub fn resolve_cli_path_with_env(
    cli_override: Option<&Path>,
    env_override: Option<&Path>,
    home: &Path,
) -> PathBuf {
    if let Some(p) = cli_override {
        return p.to_path_buf();
    }
    if let Some(p) = env_override
        && !p.as_os_str().is_empty()
    {
        return p.to_path_buf();
    }
    home.join(".skills-manager")
        .join("bin")
        .join("skills-manager-cli")
}

fn preflight_err(missing_path: &Path, reason: impl std::fmt::Display) -> anyhow::Error {
    anyhow!(
        "Skills Manager pre-flight failed at '{}': {reason}. Install or initialize Skills Manager first: https://skillsmanager.dev",
        missing_path.display()
    )
}

/// Pure read-only pre-flight check before ever spawning `skills-manager-cli`.
///
/// Refuses to spawn `skills-manager-cli` unless:
/// 1. `$HOME/.skills-manager` exists and is a directory.
/// 2. The resolved `cli_path` exists, is a regular file (following symlinks), and is executable.
/// 3. `$HOME/.skills-manager/skills-manager.db` exists, is a regular file, and is non-empty.
pub fn preflight_skills_manager(home: &Path, cli_path: &Path) -> Result<()> {
    let sm_dir = home.join(".skills-manager");
    let sm_meta = fs::metadata(&sm_dir).map_err(|e| preflight_err(&sm_dir, e))?;
    if !sm_meta.is_dir() {
        return Err(preflight_err(&sm_dir, "expected a directory"));
    }

    let cli_meta = fs::metadata(cli_path).map_err(|e| preflight_err(cli_path, e))?;
    if !cli_meta.is_file() {
        return Err(preflight_err(
            cli_path,
            "skills-manager-cli path is not a regular file",
        ));
    }
    if cli_meta.permissions().mode() & 0o111 == 0 {
        return Err(preflight_err(
            cli_path,
            "skills-manager-cli binary is not executable",
        ));
    }

    let db_path = sm_dir.join("skills-manager.db");
    let db_meta = fs::metadata(&db_path).map_err(|e| preflight_err(&db_path, e))?;
    if !db_meta.is_file() {
        return Err(preflight_err(&db_path, "expected a regular database file"));
    }
    if db_meta.len() == 0 {
        return Err(preflight_err(
            &db_path,
            "skills-manager.db is empty (0 bytes)",
        ));
    }

    Ok(())
}

/// Loads the Skills Manager catalog using `$HOME` from the process environment.
pub fn load_catalog(cli_override: Option<&Path>) -> Result<Catalog> {
    load_catalog_with_home(&catalog_home()?, cli_override)
}

fn catalog_home() -> Result<PathBuf> {
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            preflight_err(
                Path::new("$HOME/.skills-manager"),
                "HOME environment variable is not set",
            )
        })
}

/// Runs pure read-only pre-flight checks and executes `skills list --json` (never `--skills-root`).
pub fn load_catalog_with_home(home: &Path, cli_override: Option<&Path>) -> Result<Catalog> {
    let cli_path = resolve_cli_path(cli_override, home);
    load_catalog_with_paths(home, &cli_path)
}

/// Runs pre-flight and queries `skills list --json` against an explicit `home` and `cli_path`.
pub fn load_catalog_with_paths(home: &Path, cli_path: &Path) -> Result<Catalog> {
    preflight_skills_manager(home, cli_path)?;

    let skills: Vec<SkillInfo> = run_cli_json(home, cli_path, &["--json", "skills", "list"])?;

    Ok(Catalog {
        installed_agents: crate::agent::detect_installed(),
        skills,
    })
}

/// On-demand reader that queries Skills Manager presets and joins their member skills
/// for explicit import into `agent-env`'s `registry.toml`.
pub fn load_skills_manager_presets(cli_override: Option<&Path>) -> Result<Vec<ImportedPreset>> {
    load_skills_manager_presets_with_home(&catalog_home()?, cli_override)
}

/// Runs pure read-only pre-flight checks and sequentially queries `skills list` and
/// `presets list` with `--json` using an explicit `home`.
pub fn load_skills_manager_presets_with_home(
    home: &Path,
    cli_override: Option<&Path>,
) -> Result<Vec<ImportedPreset>> {
    let cli_path = resolve_cli_path(cli_override, home);
    load_skills_manager_presets_with_paths(home, &cli_path)
}

/// Runs pre-flight and sequential CLI queries (`skills list`, then `presets list`)
/// against an explicit `home` and `cli_path`.
pub fn load_skills_manager_presets_with_paths(
    home: &Path,
    cli_path: &Path,
) -> Result<Vec<ImportedPreset>> {
    preflight_skills_manager(home, cli_path)?;

    // Sequential execution is mandatory because skills-manager-cli acquires
    // $HOME/.skills-manager/.skills-manager.lock on every invocation.
    let skills: Vec<RawSkillsManagerSkillRef> =
        run_cli_json(home, cli_path, &["--json", "skills", "list"])?;
    let presets: Vec<RawSkillsManagerPreset> =
        run_cli_json(home, cli_path, &["--json", "presets", "list"])?;

    let mut merged: BTreeMap<String, ImportedPreset> = BTreeMap::new();
    for raw in presets {
        let name = raw.name.trim();
        if name.is_empty() {
            continue;
        }
        let description = raw
            .description
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(str::to_owned);
        let member_skills: BTreeSet<String> = skills
            .iter()
            .filter(|skill| {
                crate::fs_ops::validate_skill_name(&skill.name).is_ok()
                    && ((!raw.id.is_empty() && skill.preset_ids.iter().any(|id| id == &raw.id))
                        || skill.presets.iter().any(|p| p.trim() == name))
            })
            .map(|skill| skill.name.clone())
            .collect();

        merged
            .entry(name.to_owned())
            .and_modify(|existing| {
                if existing.description.is_none() {
                    existing.description.clone_from(&description);
                }
                existing.skills.extend(member_skills.iter().cloned());
            })
            .or_insert_with(|| ImportedPreset {
                name: name.to_owned(),
                description,
                skills: member_skills,
            });
    }

    Ok(merged.into_values().collect())
}

fn run_cli_json<T: for<'de> Deserialize<'de>>(
    home: &Path,
    cli_path: &Path,
    args: &[&str],
) -> Result<T> {
    let cmd_desc = format!("{} {}", cli_path.display(), args.join(" "));
    let output = Command::new(cli_path)
        .args(args)
        .env("HOME", home)
        .output()
        .with_context(|| format!("failed running '{cmd_desc}'"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("exited with status {}", output.status)
        } else {
            format!("exited with status {}: {stderr}", output.status)
        };
        bail!("failed running '{cmd_desc}': {detail}");
    }

    serde_json::from_slice(&output.stdout)
        .with_context(|| format!("JSON error (parsing output of '{cmd_desc}')"))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use tempfile::TempDir;

    use super::{
        Catalog, ImportedPreset, load_catalog_with_paths, load_skills_manager_presets_with_paths,
        preflight_skills_manager, resolve_cli_path_with_env,
    };

    #[test]
    fn resolve_cli_path_respects_precedence() {
        let home = Path::new("/tmp/fake-home");
        assert_eq!(
            resolve_cli_path_with_env(
                Some(Path::new("/custom/cli")),
                Some(Path::new("/env/cli")),
                home
            ),
            PathBuf::from("/custom/cli")
        );
        assert_eq!(
            resolve_cli_path_with_env(None, Some(Path::new("/env/cli")), home),
            PathBuf::from("/env/cli")
        );
        assert_eq!(
            resolve_cli_path_with_env(None, None, home),
            PathBuf::from("/tmp/fake-home/.skills-manager/bin/skills-manager-cli")
        );
    }

    #[test]
    fn preflight_fails_with_zero_writes_on_uninitialized_home() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let cli_path = home.join(".skills-manager/bin/skills-manager-cli");

        // 1. Missing .skills-manager directory
        let err = preflight_skills_manager(&home, &cli_path).unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("Skills Manager pre-flight failed"), "{msg}");
        assert!(msg.contains("https://skillsmanager.dev"), "{msg}");
        assert!(!home.join(".skills-manager").exists());

        // 2. Non-executable CLI
        fs::create_dir_all(home.join(".skills-manager/bin")).unwrap();
        fs::write(&cli_path, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&cli_path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(home.join(".skills-manager/skills-manager.db"), b"sqlite").unwrap();
        let err = preflight_skills_manager(&home, &cli_path).unwrap_err();
        assert!(format!("{err:#}").contains("not executable"));

        // 3. Empty (0-byte) database
        fs::set_permissions(&cli_path, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(home.join(".skills-manager/skills-manager.db"), b"").unwrap();
        let err = preflight_skills_manager(&home, &cli_path).unwrap_err();
        assert!(format!("{err:#}").contains("empty (0 bytes)"));

        // 4. Valid initialized state passes
        fs::write(
            home.join(".skills-manager/skills-manager.db"),
            b"sqlite-data",
        )
        .unwrap();
        preflight_skills_manager(&home, &cli_path).unwrap();
    }

    #[test]
    fn load_catalog_parses_skills_only_ignoring_skills_manager_presets() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let sm_dir = home.join(".skills-manager");
        fs::create_dir_all(sm_dir.join("bin")).unwrap();
        fs::write(sm_dir.join("skills-manager.db"), b"sqlite-fixture").unwrap();

        let log_file = tmp.path().join("invocations.log");
        let cli_path = sm_dir.join("bin/skills-manager-cli");
        let script = format!(
            r#"#!/bin/sh
echo "$HOME|$*" >> "{}"
case "$*" in
  "--json skills list")
    cat <<'EOF'
[{{"id":"sk-1","name":"rust-review","description":"Review Rust","path":"/tmp/lib/rust-review","enabled":true,"tags":["rust"],"source_type":"local","source_ref":null,"preset_ids":["p-1"],"presets":["Rust"],"deployed_to":["codex"]}}]
EOF
    ;;
  *)
    exit 1
    ;;
esac
"#,
            log_file.display()
        );
        fs::write(&cli_path, script).unwrap();
        fs::set_permissions(&cli_path, fs::Permissions::from_mode(0o755)).unwrap();

        let catalog: Catalog = load_catalog_with_paths(&home, &cli_path).unwrap();
        assert_eq!(catalog.skills.len(), 1);
        assert_eq!(catalog.skills[0].name, "rust-review");
        assert_eq!(catalog.skills[0].deployed_to, vec!["codex"]);

        let log = fs::read_to_string(&log_file).unwrap();
        let lines: Vec<_> = log.lines().collect();
        assert_eq!(
            lines,
            vec![format!("{}|--json skills list", home.display())]
        );
        assert!(!log.contains("--skills-root"));
    }

    #[test]
    fn load_skills_manager_presets_joins_skills_sequentially_and_deduplicates() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let sm_dir = home.join(".skills-manager");
        fs::create_dir_all(sm_dir.join("bin")).unwrap();
        fs::write(sm_dir.join("skills-manager.db"), b"sqlite-fixture").unwrap();

        let log_file = tmp.path().join("invocations.log");
        let cli_path = sm_dir.join("bin/skills-manager-cli");
        let script = format!(
            r#"#!/bin/sh
echo "$HOME|$*" >> "{}"
case "$*" in
  "--json skills list")
    cat <<'EOF'
[
  {{"id":"sk-1","name":"rust-best","preset_ids":["p-1"],"presets":[]}},
  {{"id":"sk-2","name":"rust-review","preset_ids":[],"presets":["Rust"]}},
  {{"id":"sk-3","name":"../escape","preset_ids":["p-1"],"presets":["Rust"]}},
  {{"id":"sk-4","name":"extra-rust","preset_ids":["p-dup"],"presets":[]}}
]
EOF
    ;;
  "--json presets list")
    cat <<'EOF'
[
  {{"id":"p-1","name":" Rust ","description":" Core Rust "}},
  {{"id":"p-dup","name":"Rust","description":"Ignored duplicate desc"}},
  {{"id":"p-empty","name":"Empty","description":"   "}},
  {{"id":"p-blank","name":"   ","description":"Skip me"}}
]
EOF
    ;;
  *)
    exit 1
    ;;
esac
"#,
            log_file.display()
        );
        fs::write(&cli_path, script).unwrap();
        fs::set_permissions(&cli_path, fs::Permissions::from_mode(0o755)).unwrap();

        let imported = load_skills_manager_presets_with_paths(&home, &cli_path).unwrap();
        assert_eq!(
            imported,
            vec![
                ImportedPreset {
                    name: "Empty".into(),
                    description: None,
                    skills: Default::default(),
                },
                ImportedPreset {
                    name: "Rust".into(),
                    description: Some("Core Rust".into()),
                    skills: ["extra-rust", "rust-best", "rust-review"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                },
            ]
        );

        let log = fs::read_to_string(&log_file).unwrap();
        let lines: Vec<_> = log.lines().collect();
        assert_eq!(
            lines,
            vec![
                format!("{}|--json skills list", home.display()),
                format!("{}|--json presets list", home.display()),
            ]
        );
        assert!(!log.contains("--skills-root"));
    }
}
