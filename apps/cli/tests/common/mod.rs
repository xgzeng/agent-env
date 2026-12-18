//! Shared test harness for acceptance tests (#1–#12).

#![allow(dead_code)]

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

use agent_env::registry::Registry;
use agent_env::skill::Skill;

pub fn write_presets_file(reg_dir: &Path, toml: &str) {
    fs::create_dir_all(reg_dir).unwrap();
    fs::write(agent_env::registry::presets_path(reg_dir), toml).unwrap();
}

pub fn write_server_file(reg_dir: &Path, name: &str, toml: &str) {
    fs::create_dir_all(agent_env::registry::mcps_dir(reg_dir)).unwrap();
    fs::write(agent_env::registry::server_path(reg_dir, name), toml).unwrap();
}

pub fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_agent-env")
}

pub fn git_exec(dir: &Path, args: &[&str]) -> Output {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed in {}: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

pub fn init_git_repo(dir: &Path) {
    git_exec(dir, &["init", "-q"]);
    git_exec(dir, &["config", "user.email", "test@example.com"]);
    git_exec(dir, &["config", "user.name", "Test User"]);
}

pub fn git_status_porcelain(dir: &Path) -> String {
    let out = git_exec(dir, &["status", "--porcelain"]);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub struct TestWorkspace {
    pub _tmp: TempDir,
    pub home: PathBuf,
    pub project: PathBuf,
    pub central_lib: PathBuf,
    pub cli_script: PathBuf,
    pub bin_dir: PathBuf,
    pub fake_shell: PathBuf,
}

impl TestWorkspace {
    pub fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let project = tmp.path().join("project");
        let central_lib = tmp.path().join("central-lib");
        let bin_dir = tmp.path().join("bin");
        let fake_shell = tmp.path().join("fake-shell");
        fs::create_dir_all(home.join(".skills-manager/bin")).unwrap();
        fs::write(
            home.join(".skills-manager/skills-manager.db"),
            b"fixture-db",
        )
        .unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&central_lib).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();
        if let Some(cat) = ["/bin/cat", "/usr/bin/cat"]
            .into_iter()
            .find(|candidate| Path::new(candidate).is_file())
        {
            symlink(cat, bin_dir.join("cat")).unwrap();
        }
        fs::write(&fake_shell, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(&fake_shell, fs::Permissions::from_mode(0o755)).unwrap();
        let cli_script = tmp.path().join("fixture-skills-manager-cli");

        let ws = Self {
            _tmp: tmp,
            home,
            project,
            central_lib,
            cli_script,
            bin_dir,
            fake_shell,
        };
        ws.install_agent_stubs(&ws.default_installed_agents());
        ws
    }

    pub fn registry_dir(&self) -> PathBuf {
        self.home.join(".config/agent-env")
    }

    pub fn write_presets(&self, toml: &str) -> PathBuf {
        let dir = self.registry_dir();
        write_presets_file(&dir, toml);
        dir
    }

    pub fn write_server(&self, name: &str, toml: &str) -> PathBuf {
        let dir = self.registry_dir();
        write_server_file(&dir, name, toml);
        dir
    }

    pub fn add_central_skill(&self, name: &str, skill_md: &str) -> Skill {
        let dir = self.central_lib.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), skill_md).unwrap();
        Skill {
            name: name.to_string(),
            description: Some(format!("Description for {name}")),
            path: dir,
            tags: vec![],
            source_type: Some("local".to_string()),
            source_ref: None,
            deployed_to: vec![],
        }
    }

    pub fn default_installed_agents(&self) -> BTreeSet<String> {
        ["codex", "claude_code"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    pub fn install_agent_stubs(&self, installed: &BTreeSet<String>) {
        for (key, binary) in [
            ("codex", "codex"),
            ("claude_code", "claude"),
            ("antigravity", "agy"),
        ] {
            let path = self.bin_dir.join(binary);
            if installed.contains(key) {
                fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            } else {
                let _ = fs::remove_file(&path);
            }
        }
    }

    /// Writes an executable shell fixture serving `catalog` to `self.cli_script`.
    pub fn write_catalog_cli(&self, catalog: &Registry) {
        self.install_agent_stubs(&catalog.installed_agents);
        let skills_json = serde_json::Value::Array(
            catalog
                .skills
                .values()
                .map(|skill| {
                    serde_json::json!({
                        "name": skill.name,
                        "description": skill.description,
                        "path": skill.path,
                        "tags": skill.tags,
                        "source_type": skill.source_type,
                        "source_ref": skill.source_ref,
                        "deployed_to": skill.deployed_to,
                    })
                })
                .collect(),
        );

        let script = format!(
            "#!/bin/sh\ncase \"$*\" in\n  \"--json skills list\")\n    cat <<'EOF'\n{skills_json}\nEOF\n    ;;\n  *)\n    echo \"unexpected args: $*\" >&2\n    exit 1\n    ;;\nesac\n"
        );
        fs::write(&self.cli_script, script).unwrap();
        fs::set_permissions(&self.cli_script, fs::Permissions::from_mode(0o755)).unwrap();
    }

    pub fn run_cli(&self, args: &[&str]) -> Output {
        Command::new(bin())
            .env("HOME", &self.home)
            .env_remove("XDG_CONFIG_HOME")
            .env("PATH", &self.bin_dir)
            .env("SHELL", &self.fake_shell)
            .arg("--project")
            .arg(&self.project)
            .arg("--skills-manager-cli")
            .arg(&self.cli_script)
            .args(args)
            .output()
            .expect("spawn agent-env")
    }

    pub fn spawn_cli(&self, args: &[&str]) -> std::process::Child {
        Command::new(bin())
            .env("HOME", &self.home)
            .env_remove("XDG_CONFIG_HOME")
            .env("PATH", &self.bin_dir)
            .env("SHELL", &self.fake_shell)
            .arg("--project")
            .arg(&self.project)
            .arg("--skills-manager-cli")
            .arg(&self.cli_script)
            .args(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn agent-env")
    }
}
