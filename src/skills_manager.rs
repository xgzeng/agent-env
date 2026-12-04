//! Read-only Skills Manager pre-flight checks and sequential `skills-manager-cli --json` loader.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use serde::{Deserialize, Serialize};

use crate::error::AppError;

/// Complete catalog loaded from `skills-manager-cli --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub agents: Vec<AgentInfo>,
    pub skills: Vec<SkillInfo>,
    pub presets: Vec<PresetInfo>,
}

impl Catalog {
    /// Returns protected Skills Manager and global agent paths that project operations must never overlap.
    pub fn protected_paths(&self, home: Option<&Path>) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(h) = home {
            out.push(h.join(".skills-manager"));
        }
        for skill in &self.skills {
            if !skill.path.as_os_str().is_empty() {
                out.push(skill.path.clone());
            }
        }
        for agent in &self.agents {
            if let Some(dir) = &agent.skills_dir
                && !dir.as_os_str().is_empty()
            {
                out.push(dir.clone());
            }
        }
        out
    }

    /// Finds a skill in the central catalog by exact name.
    pub fn find_skill(&self, name: &str) -> Option<&SkillInfo> {
        self.skills.iter().find(|s| s.name == name)
    }

    /// Finds a preset in the catalog by exact name.
    pub fn find_preset(&self, name: &str) -> Option<&PresetInfo> {
        self.presets.iter().find(|p| p.name == name)
    }

    /// Finds an agent in the catalog by exact key.
    pub fn find_agent(&self, key: &str) -> Option<&AgentInfo> {
        self.agents.iter().find(|a| a.key == key)
    }
}

/// Agent registry entry from `skills-manager-cli --json agents list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub key: String,
    pub display_name: String,
    pub installed: bool,
    pub enabled: bool,
    #[serde(default)]
    pub skills_dir: Option<PathBuf>,
    #[serde(default)]
    pub project_relative_skills_dir: Option<String>,
    #[serde(default)]
    pub is_custom: bool,
    #[serde(default)]
    pub category: Option<String>,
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
    pub preset_ids: Vec<String>,
    #[serde(default)]
    pub presets: Vec<String>,
    #[serde(default)]
    pub deployed_to: Vec<String>,
}

/// Preset entry from `skills-manager-cli --json presets list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetInfo {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub sort_order: i64,
    #[serde(default)]
    pub skill_count: usize,
    #[serde(default)]
    pub active: bool,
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

/// Pure read-only pre-flight check before ever spawning `skills-manager-cli`.
///
/// Refuses to spawn `skills-manager-cli` unless:
/// 1. `$HOME/.skills-manager` exists and is a directory.
/// 2. The resolved `cli_path` exists, is a regular file (following symlinks), and is executable.
/// 3. `$HOME/.skills-manager/skills-manager.db` exists, is a regular file, and is non-empty.
pub fn preflight_skills_manager(home: &Path, cli_path: &Path) -> Result<(), AppError> {
    let sm_dir = home.join(".skills-manager");
    let sm_meta = fs::metadata(&sm_dir).map_err(|e| AppError::SkillsManagerPreflight {
        missing_path: sm_dir.clone(),
        reason: e.to_string(),
    })?;
    if !sm_meta.is_dir() {
        return Err(AppError::SkillsManagerPreflight {
            missing_path: sm_dir,
            reason: "expected a directory".to_string(),
        });
    }

    let cli_meta = fs::metadata(cli_path).map_err(|e| AppError::SkillsManagerPreflight {
        missing_path: cli_path.to_path_buf(),
        reason: e.to_string(),
    })?;
    if !cli_meta.is_file() {
        return Err(AppError::SkillsManagerPreflight {
            missing_path: cli_path.to_path_buf(),
            reason: "skills-manager-cli path is not a regular file".to_string(),
        });
    }
    if cli_meta.permissions().mode() & 0o111 == 0 {
        return Err(AppError::SkillsManagerPreflight {
            missing_path: cli_path.to_path_buf(),
            reason: "skills-manager-cli binary is not executable".to_string(),
        });
    }

    let db_path = sm_dir.join("skills-manager.db");
    let db_meta = fs::metadata(&db_path).map_err(|e| AppError::SkillsManagerPreflight {
        missing_path: db_path.clone(),
        reason: e.to_string(),
    })?;
    if !db_meta.is_file() {
        return Err(AppError::SkillsManagerPreflight {
            missing_path: db_path,
            reason: "expected a regular database file".to_string(),
        });
    }
    if db_meta.len() == 0 {
        return Err(AppError::SkillsManagerPreflight {
            missing_path: db_path,
            reason: "skills-manager.db is empty (0 bytes)".to_string(),
        });
    }

    Ok(())
}

/// Loads the Skills Manager catalog using `$HOME` from the process environment.
pub fn load_catalog(cli_override: Option<&Path>) -> Result<Catalog, AppError> {
    load_catalog_with_home(&catalog_home()?, cli_override)
}

/// Loads only agent eligibility for MCP commands that skip skill reconciliation.
///
/// # Errors
///
/// Reports Skills Manager preflight failures and invalid agent discovery output.
pub fn load_agents_catalog(cli_override: Option<&Path>) -> Result<Catalog, AppError> {
    let home = catalog_home()?;
    let cli_path = resolve_cli_path(cli_override, &home);
    preflight_skills_manager(&home, &cli_path)?;
    let agents = run_cli_json(&home, &cli_path, &["--json", "agents", "list"])?;
    Ok(Catalog {
        agents,
        ..Catalog::default()
    })
}

fn catalog_home() -> Result<PathBuf, AppError> {
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| AppError::SkillsManagerPreflight {
            missing_path: PathBuf::from("$HOME/.skills-manager"),
            reason: "HOME environment variable is not set".to_string(),
        })
}

/// Runs pure read-only pre-flight checks and sequentially executes
/// `agents list`, `skills list`, and `presets list` with `--json` (never `--skills-root`).
pub fn load_catalog_with_home(
    home: &Path,
    cli_override: Option<&Path>,
) -> Result<Catalog, AppError> {
    let cli_path = resolve_cli_path(cli_override, home);
    load_catalog_with_paths(home, &cli_path)
}

/// Runs pre-flight and sequential CLI queries against an explicit `home` and `cli_path`.
pub fn load_catalog_with_paths(home: &Path, cli_path: &Path) -> Result<Catalog, AppError> {
    preflight_skills_manager(home, cli_path)?;

    // Sequential execution is mandatory because skills-manager-cli acquires
    // $HOME/.skills-manager/.skills-manager.lock on every invocation.
    let agents: Vec<AgentInfo> = run_cli_json(home, cli_path, &["--json", "agents", "list"])?;
    let skills: Vec<SkillInfo> = run_cli_json(home, cli_path, &["--json", "skills", "list"])?;
    let presets: Vec<PresetInfo> = run_cli_json(home, cli_path, &["--json", "presets", "list"])?;

    Ok(Catalog {
        agents,
        skills,
        presets,
    })
}

fn run_cli_json<T: for<'de> Deserialize<'de>>(
    home: &Path,
    cli_path: &Path,
    args: &[&str],
) -> Result<T, AppError> {
    let cmd_desc = format!("{} {}", cli_path.display(), args.join(" "));
    let output = Command::new(cli_path)
        .args(args)
        .env("HOME", home)
        .output()
        .map_err(|e| AppError::SkillsManagerExec {
            command: cmd_desc.clone(),
            detail: e.to_string(),
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("exited with status {}", output.status)
        } else {
            format!("exited with status {}: {stderr}", output.status)
        };
        return Err(AppError::SkillsManagerExec {
            command: cmd_desc,
            detail,
        });
    }

    serde_json::from_slice(&output.stdout)
        .map_err(|e| AppError::json(format!("parsing output of '{cmd_desc}'"), e))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use tempfile::TempDir;

    use crate::error::AppError;

    use super::{
        Catalog, load_catalog_with_paths, preflight_skills_manager, resolve_cli_path_with_env,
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
        assert!(matches!(err, AppError::SkillsManagerPreflight { .. }));
        assert!(!home.join(".skills-manager").exists());

        // 2. Non-executable CLI
        fs::create_dir_all(home.join(".skills-manager/bin")).unwrap();
        fs::write(&cli_path, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&cli_path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(home.join(".skills-manager/skills-manager.db"), b"sqlite").unwrap();
        let err = preflight_skills_manager(&home, &cli_path).unwrap_err();
        assert!(matches!(err, AppError::SkillsManagerPreflight { .. }));

        // 3. Empty (0-byte) database
        fs::set_permissions(&cli_path, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(home.join(".skills-manager/skills-manager.db"), b"").unwrap();
        let err = preflight_skills_manager(&home, &cli_path).unwrap_err();
        assert!(matches!(err, AppError::SkillsManagerPreflight { .. }));

        // 4. Valid initialized state passes
        fs::write(home.join(".skills-manager/skills-manager.db"), b"sqlite-data").unwrap();
        preflight_skills_manager(&home, &cli_path).unwrap();
    }

    #[test]
    fn load_catalog_sequentially_parses_agents_skills_and_presets() {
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
  "--json agents list")
    cat <<'EOF'
[{{"key":"codex","display_name":"Codex","installed":true,"enabled":true,"skills_dir":"/tmp/g/codex","project_relative_skills_dir":".codex/skills","is_custom":false,"category":"coding"}},{{"key":"agents","display_name":"Universal","installed":true,"enabled":true,"skills_dir":"/tmp/g/agents","project_relative_skills_dir":".agents/skills","is_custom":false,"category":"universal"}}]
EOF
    ;;
  "--json skills list")
    cat <<'EOF'
[{{"id":"sk-1","name":"rust-review","description":"Review Rust","path":"/tmp/lib/rust-review","enabled":true,"tags":["rust"],"source_type":"local","source_ref":null,"preset_ids":["p-1"],"presets":["Rust"],"deployed_to":["codex"]}}]
EOF
    ;;
  "--json presets list")
    cat <<'EOF'
[{{"id":"p-1","name":"Rust","description":"Rust preset","icon":null,"sort_order":1,"skill_count":1,"active":true}},{{"id":"p-empty","name":"Empty","description":null,"icon":null,"sort_order":2,"skill_count":0,"active":false}}]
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
        assert_eq!(catalog.agents.len(), 2);
        assert_eq!(catalog.agents[0].key, "codex");
        assert_eq!(
            catalog.agents[0].project_relative_skills_dir.as_deref(),
            Some(".codex/skills")
        );

        assert_eq!(catalog.skills.len(), 1);
        assert_eq!(catalog.skills[0].name, "rust-review");
        assert_eq!(catalog.skills[0].presets, vec!["Rust"]);
        assert_eq!(catalog.skills[0].deployed_to, vec!["codex"]);

        assert_eq!(catalog.presets.len(), 2);
        assert_eq!(catalog.presets[1].name, "Empty");
        assert_eq!(catalog.presets[1].skill_count, 0);

        let log = fs::read_to_string(&log_file).unwrap();
        let lines: Vec<_> = log.lines().collect();
        assert_eq!(
            lines,
            vec![
                format!("{}|--json agents list", home.display()),
                format!("{}|--json skills list", home.display()),
                format!("{}|--json presets list", home.display()),
            ]
        );
        assert!(!log.contains("--skills-root"));
    }
}
